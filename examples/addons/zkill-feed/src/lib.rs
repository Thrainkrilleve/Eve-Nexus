// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Kill feed: the organisation's kills and losses from zKillboard.
//!
//! - The `poll` job (every 10 minutes) reads the members' mains, takes their alliances (or
//!   corporations, for mains outside an alliance), asks zKillboard for each one's recent
//!   kills and losses, names the new ones through ESI, keeps the latest 200, and posts the
//!   new ones that pass the settings to the add-on's Discord channel. It remembers the last
//!   5,000 kill ids it saw, so only kills it has never seen count as new. The first poll, and
//!   the first poll of an alliance that joins later, only fill the feed, so neither floods the
//!   channel with old kills.
//! - `GET /feed?show=all|kills|losses` is the feed for the page.
//! - `GET /settings` and `PUT /settings` (needs `addon.zkill-feed.settings`) are what it posts.

// The generated bindings, not this code, trip this lint.
#![allow(clippy::too_many_arguments)]

wit_bindgen::generate!({
    path: "../../../crates/addon-kit/wit",
    world: "addon-with-jobs",
});

use serde::{Deserialize, Serialize};
use serde_json::json;
use sovrel::addon::host::{Level, get_caller, log};
use sovrel::addon::kv;
use sovrel::addon::net::{HttpRequest, HttpResponse, fetch};
use sovrel::addon::org;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Kills kept.
const KEEP: usize = 200;
/// Alliances and corporations watched, the ones with the most members first.
const MAX_ENTITIES: usize = 10;
/// Discord posts per poll, at most.
const MAX_POSTS: usize = 10;
/// Kill ids remembered as seen, so a kill that drops out of the feed isn't new again.
const SEEN: usize = 5000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Kill {
    id: i64,
    time: String,
    system_id: i64,
    system: Option<String>,
    ship_id: i64,
    ship: Option<String>,
    victim_id: Option<i64>,
    victim: Option<String>,
    victim_corp_id: Option<i64>,
    victim_corp: Option<String>,
    value: f64,
    attackers: usize,
    /// One of ours died.
    loss: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
struct Settings {
    /// Post to Discord at all.
    discord: bool,
    /// Post losses too, not only kills.
    losses: bool,
    /// Only kills worth at least this much ISK.
    min_isk: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            discord: true,
            losses: true,
            min_isk: 100_000_000.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Entity {
    kind: String,
    id: i64,
    name: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Watch {
    entities: Vec<Entity>,
    polls: u64,
    updated_at: Option<u64>,
}

// zKillboard's answer: ESI killmails with a `zkb` part. Only what the feed shows is read.
#[derive(Deserialize)]
struct Killmail {
    killmail_id: i64,
    killmail_time: String,
    solar_system_id: i64,
    victim: Victim,
    #[serde(default)]
    attackers: Vec<serde::de::IgnoredAny>,
    zkb: Zkb,
}

#[derive(Deserialize)]
struct Victim {
    character_id: Option<i64>,
    corporation_id: Option<i64>,
    alliance_id: Option<i64>,
    ship_type_id: i64,
}

#[derive(Deserialize)]
struct Zkb {
    #[serde(rename = "totalValue", default)]
    total_value: f64,
}

fn load<T: for<'de> Deserialize<'de> + Default>(key: &str) -> Result<T, String> {
    Ok(kv::get(key)?
        .and_then(|v| serde_json::from_slice(&v).ok())
        .unwrap_or_default())
}

fn save<T: Serialize>(key: &str, value: &T) -> Result<(), String> {
    kv::set(key, &serde_json::to_vec(value).map_err(|e| e.to_string())?)
}

fn get(url: &str) -> Result<HttpResponse, String> {
    fetch(&HttpRequest {
        method: "GET".into(),
        url: url.into(),
        headers: vec![("accept".into(), "application/json".into())],
        body: vec![],
    })
}

/// The alliances (or corporations, outside an alliance) of the members' mains, most members
/// first.
fn entities() -> Result<Vec<Entity>, String> {
    let mut count: BTreeMap<(&'static str, i64), usize> = BTreeMap::new();
    for m in org::members()? {
        let Some(main) = m.main else { continue };
        let key = match (main.alliance, main.corporation) {
            (Some(a), _) => ("alliance", a.id),
            (None, Some(c)) => ("corporation", c.id),
            _ => continue,
        };
        *count.entry(key).or_default() += 1;
    }
    let mut list: Vec<_> = count.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(list
        .into_iter()
        .take(MAX_ENTITIES)
        .map(|((kind, id), _)| Entity {
            kind: kind.into(),
            id,
            name: None,
        })
        .collect())
}

/// Names for ids, from ESI. Missing names stay missing.
fn names(ids: impl IntoIterator<Item = i64>) -> HashMap<i64, String> {
    let ids: Vec<i64> = ids
        .into_iter()
        .filter(|i| *i > 0)
        .collect::<HashSet<_>>()
        .into_iter()
        .take(1000)
        .collect();
    if ids.is_empty() {
        return HashMap::new();
    }
    #[derive(Deserialize)]
    struct Named {
        id: i64,
        name: String,
    }
    let res = fetch(&HttpRequest {
        method: "POST".into(),
        url: "https://esi.evetech.net/universe/names/".into(),
        headers: vec![
            ("content-type".into(), "application/json".into()),
            ("x-compatibility-date".into(), "2025-08-26".into()),
        ],
        body: serde_json::to_vec(&ids).unwrap_or_default(),
    });
    match res {
        Ok(r) if r.status == 200 => serde_json::from_slice::<Vec<Named>>(&r.body)
            .map(|v| v.into_iter().map(|n| (n.id, n.name)).collect())
            .unwrap_or_default(),
        Ok(r) => {
            log(Level::Warn, &format!("ESI names answered {}", r.status));
            HashMap::new()
        }
        Err(e) => {
            log(Level::Warn, &format!("ESI names: {e}"));
            HashMap::new()
        }
    }
}

/// `1.2B`, `340M`, `12K`.
fn isk(v: f64) -> String {
    let (n, unit) = match v {
        v if v >= 1e12 => (v / 1e12, "T"),
        v if v >= 1e9 => (v / 1e9, "B"),
        v if v >= 1e6 => (v / 1e6, "M"),
        v if v >= 1e3 => (v / 1e3, "K"),
        v => (v, ""),
    };
    if n >= 100.0 || unit.is_empty() {
        format!("{n:.0}{unit}")
    } else {
        format!("{n:.1}{unit}")
    }
}

fn post_line(k: &Kill) -> String {
    let who = k
        .victim
        .as_deref()
        .or(k.victim_corp.as_deref())
        .unwrap_or("Someone");
    let ship = k.ship.as_deref().unwrap_or("ship");
    let place = k.system.as_deref().unwrap_or("space");
    let what = if k.loss { "Loss" } else { "Kill" };
    format!(
        "**{what}:** {who} lost a {ship} in {place}, {} ISK, {} attacker{}. https://zkillboard.com/kill/{}/",
        isk(k.value),
        k.attackers,
        if k.attackers == 1 { "" } else { "s" },
        k.id
    )
}

fn should_post(s: &Settings, k: &Kill) -> bool {
    s.discord && (s.losses || !k.loss) && k.value >= s.min_isk
}

fn poll() -> Result<(), String> {
    let mut watch: Watch = load("watch")?;
    let mut list = entities()?;
    if list.is_empty() {
        log(
            Level::Info,
            "No members with a corporation yet; nothing to watch",
        );
        return Ok(());
    }
    let ours: HashSet<i64> = list.iter().map(|e| e.id).collect();
    let mut feed: Vec<Kill> = load("feed")?;
    let mut seen: Vec<i64> = load("seen")?;
    let mut known: HashSet<i64> = feed
        .iter()
        .map(|k| k.id)
        .chain(seen.iter().copied())
        .collect();
    let mut new: Vec<Kill> = vec![];
    // Kills of alliances watched for the first time: history, not news.
    let mut history: HashSet<i64> = HashSet::new();
    for e in &list {
        let first_time = !watch.entities.iter().any(|w| w.id == e.id);
        let url = format!("https://zkillboard.com/api/{}ID/{}/", e.kind, e.id);
        let res = match get(&url) {
            Ok(r) if r.status == 200 => r,
            Ok(r) => {
                log(
                    Level::Warn,
                    &format!("zKillboard answered {} for {url}", r.status),
                );
                continue;
            }
            Err(err) => {
                log(Level::Warn, &format!("zKillboard: {err}"));
                continue;
            }
        };
        let kms: Vec<Killmail> = serde_json::from_slice(&res.body)
            .map_err(|err| format!("zKillboard's answer for {url}: {err}"))?;
        for km in kms {
            if !known.insert(km.killmail_id) {
                continue;
            }
            if first_time {
                history.insert(km.killmail_id);
            }
            let v = &km.victim;
            let loss = [v.alliance_id, v.corporation_id]
                .into_iter()
                .flatten()
                .any(|id| ours.contains(&id));
            new.push(Kill {
                id: km.killmail_id,
                time: km.killmail_time,
                system_id: km.solar_system_id,
                system: None,
                ship_id: v.ship_type_id,
                ship: None,
                victim_id: v.character_id,
                victim: None,
                victim_corp_id: v.corporation_id,
                victim_corp: None,
                value: km.zkb.total_value,
                attackers: km.attackers.len(),
                loss,
            });
        }
    }
    seen.extend(new.iter().map(|k| k.id));
    let drop = seen.len().saturating_sub(SEEN);
    seen.drain(..drop);
    // Only the newest are kept, so only those are named.
    new.sort_by(|a, b| b.time.cmp(&a.time));
    new.truncate(KEEP);
    let named = names(
        new.iter()
            .flat_map(|k| {
                [
                    Some(k.system_id),
                    Some(k.ship_id),
                    k.victim_id,
                    k.victim_corp_id,
                ]
            })
            .flatten()
            .chain(list.iter().filter(|e| e.name.is_none()).map(|e| e.id)),
    );
    let name = |id: Option<i64>| id.and_then(|i| named.get(&i).cloned());
    for k in &mut new {
        k.system = name(Some(k.system_id));
        k.ship = name(Some(k.ship_id));
        k.victim = name(k.victim_id);
        k.victim_corp = name(k.victim_corp_id);
    }
    for e in &mut list {
        e.name = name(Some(e.id)).or_else(|| {
            watch
                .entities
                .iter()
                .find(|w| w.id == e.id)
                .and_then(|w| w.name.clone())
        });
    }

    let first = watch.polls == 0;
    if !first && !new.is_empty() {
        let settings: Settings = load("settings")?;
        let mut posts: Vec<&Kill> = new
            .iter()
            .filter(|k| !history.contains(&k.id) && should_post(&settings, k))
            .collect();
        // Oldest first, as they happened.
        posts.reverse();
        let skipped = posts.len().saturating_sub(MAX_POSTS);
        for k in posts.into_iter().skip(skipped) {
            if let Err(e) = org::discord_send(&post_line(k)) {
                log(Level::Warn, &format!("Discord: {e}"));
                break;
            }
        }
        if skipped > 0 {
            log(
                Level::Info,
                &format!("Posted the newest {MAX_POSTS}; skipped {skipped}"),
            );
        }
    }

    let added = new.len();
    feed.extend(new);
    feed.sort_by(|a, b| b.time.cmp(&a.time));
    feed.truncate(KEEP);
    save("feed", &feed)?;
    save("seen", &seen)?;
    watch.entities = list;
    watch.polls += 1;
    watch.updated_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs());
    save("watch", &watch)?;
    if added > 0 {
        log(Level::Info, &format!("{added} new kills"));
    }
    Ok(())
}

fn answer(status: u16, body: serde_json::Value) -> Response {
    Response {
        status,
        body: body.to_string().into_bytes(),
    }
}

fn route(req: &Request) -> Result<Response, String> {
    let caller = get_caller().ok_or("no caller")?;
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/feed") => {
            let show = req
                .query
                .split('&')
                .find_map(|p| p.strip_prefix("show="))
                .unwrap_or("all");
            let feed: Vec<Kill> = load("feed")?;
            let watch: Watch = load("watch")?;
            let kills: Vec<&Kill> = feed
                .iter()
                .filter(|k| match show {
                    "kills" => !k.loss,
                    "losses" => k.loss,
                    _ => true,
                })
                .take(100)
                .collect();
            Ok(answer(
                200,
                json!({
                    "kills": kills,
                    "watching": watch.entities,
                    "updated_at": watch.updated_at,
                    "can_configure": caller.permissions.iter().any(|p| p == "settings"),
                }),
            ))
        }
        ("GET", "/settings") => Ok(answer(200, json!(load::<Settings>("settings")?))),
        ("PUT", "/settings") => {
            if !caller.permissions.iter().any(|p| p == "settings") {
                return Ok(answer(
                    403,
                    json!({ "error": "You can't change the kill feed" }),
                ));
            }
            let Ok(s) = serde_json::from_slice::<Settings>(&req.body) else {
                return Ok(answer(
                    400,
                    json!({ "error": "Those settings aren't valid" }),
                ));
            };
            if !(0.0..=1e15).contains(&s.min_isk) {
                return Ok(answer(
                    400,
                    json!({ "error": "The ISK floor is out of range" }),
                ));
            }
            save("settings", &s)?;
            log(
                Level::Info,
                &format!(
                    "{} changed the settings",
                    caller.main_character_name.as_deref().unwrap_or("Someone")
                ),
            );
            Ok(answer(200, json!(s)))
        }
        _ => Ok(answer(404, json!({ "error": "Not found" }))),
    }
}

struct Feed;

impl Guest for Feed {
    fn handle_request(req: Request) -> Response {
        route(&req).unwrap_or_else(|e| {
            log(Level::Error, &e);
            answer(500, json!({ "error": "Something went wrong" }))
        })
    }

    fn run_job(name: String) -> Result<(), String> {
        match name.as_str() {
            "poll" => poll(),
            _ => Err(format!("no job named {name}")),
        }
    }
}

export!(Feed);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isk_reads_well() {
        assert_eq!(isk(1_234_000_000.0), "1.2B");
        assert_eq!(isk(340_000_000.0), "340M");
        assert_eq!(isk(999.0), "999");
    }

    #[test]
    fn settings_filter_posts() {
        let k = |loss, value| Kill {
            id: 1,
            time: String::new(),
            system_id: 30000142,
            system: Some("Jita".into()),
            ship_id: 587,
            ship: Some("Rifter".into()),
            victim_id: None,
            victim: Some("A pilot".into()),
            victim_corp_id: None,
            victim_corp: None,
            value,
            attackers: 1,
            loss,
        };
        let s = Settings::default();
        assert!(should_post(&s, &k(false, 2e8)));
        assert!(!should_post(&s, &k(false, 1e7)));
        assert!(!should_post(
            &Settings {
                losses: false,
                ..s.clone()
            },
            &k(true, 2e8)
        ));
        assert!(
            post_line(&k(true, 2e8))
                .starts_with("**Loss:** A pilot lost a Rifter in Jita, 200M ISK, 1 attacker.")
        );
    }
}
