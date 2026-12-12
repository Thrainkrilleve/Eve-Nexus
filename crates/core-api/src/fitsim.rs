// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Fit simulator (docs/design/fit-simulator.md): ship stats for a doctrine fit, worked out by
//! EVEShip.fit's dogma engine (`esf-dogma-engine`, MIT) from the fit's EFT text and a set of
//! skills.
//!
//! - **Data:** `sde.dat` from `sde_dogma_file`, which the SDE sync fills. It is loaded once and
//!   kept in memory; a new stored version is loaded on the next request that sees it.
//! - **Fit:** the stored EFT text, read by the engine's EFT importer and then set up the way EVE
//!   sets up an imported fit ([`Engine::simulation`]): drones launched up to what the ship can
//!   control, one of each limited group running, ammo loaded. The fit page can then change any
//!   module's state, charge or drone count ([`Sim::apply`]).
//! - **Implants and boosters:** every published implant and booster in the data, by slot
//!   ([`Engine::augments`]); a profile flies with the ones it is given ([`Engine::stats_with`]).
//! - **Stats:** read from the engine's attributes by name, including the ones EVEShip.fit adds
//!   (DPS, volley, EHP, align time, capacitor stability).

use esf_data::{InfoNameSde, Sde};
pub use esf_dogma_engine::State;
use esf_dogma_engine::{
    Calculation, Charge, Fit, FitItem, Options, Resource, Rule, Slot, SlotKind, Target, calculate,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock, RwLock};
use tokio::sync::Mutex;

/// Skills are category 16 in the SDE.
const SKILL_CATEGORY: i32 = 16;
/// Implants and boosters (boosters include cerebral accelerators and other consumables).
const IMPLANT_CATEGORY: i32 = 20;
/// More implants and boosters than anyone can plug in at once; only stops abuse.
pub const MAX_AUGMENTS: usize = 64;
const DRONE_CATEGORY: i32 = 18;
const FIGHTER_CATEGORY: i32 = 87;
const CHARGE_GROUPS: [&str; 5] = [
    "chargeGroup1",
    "chargeGroup2",
    "chargeGroup3",
    "chargeGroup4",
    "chargeGroup5",
];
const DAMAGE: [&str; 4] = [
    "emDamage",
    "thermalDamage",
    "kineticDamage",
    "explosiveDamage",
];
/// Signature radii the lock times are shown against: frigate, cruiser, battleship.
pub const LOCK_TARGETS: [f64; 3] = [35.0, 125.0, 400.0];

/// The engine's data, loaded.
pub struct Engine {
    pub version: String,
    sde: Sde,
    /// Published types by group, built on first use: where the charges for a module are found.
    by_group: OnceLock<HashMap<i32, Vec<i32>>>,
    /// Every published implant and booster, built on first use.
    augments: OnceLock<Augments>,
}

static LOADED: RwLock<Option<Arc<Engine>>> = RwLock::new(None);
static LOADING: Mutex<()> = Mutex::const_new(());

fn cached() -> Option<Arc<Engine>> {
    LOADED.read().ok().and_then(|g| g.clone())
}

/// The loaded engine data, or `None` before the first `sde.dat` has been fetched.
pub async fn engine(db: &PgPool) -> Result<Option<Arc<Engine>>, sqlx::Error> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT version FROM sde_dogma_file WHERE id = 1")
            .fetch_optional(db)
            .await?;
    let Some(stored) = stored else {
        return Ok(None);
    };
    if let Some(e) = cached().filter(|e| e.version == stored) {
        return Ok(Some(e));
    }
    // One request loads it; the others wait and then find it loaded.
    let _guard = LOADING.lock().await;
    if let Some(e) = cached().filter(|e| e.version == stored) {
        return Ok(Some(e));
    }
    let row: Option<(String, Vec<u8>)> =
        sqlx::query_as("SELECT version, data FROM sde_dogma_file WHERE id = 1")
            .fetch_optional(db)
            .await?;
    let Some((version, data)) = row else {
        return Ok(None);
    };
    let loaded = tokio::task::spawn_blocking(move || Sde::new(data))
        .await
        .map_err(|e| sqlx::Error::Protocol(format!("loading sde.dat: {e}")))?;
    match loaded {
        Ok(sde) => {
            let engine = Arc::new(Engine::new(version, sde));
            if let Ok(mut slot) = LOADED.write() {
                *slot = Some(engine.clone());
            }
            Ok(Some(engine))
        }
        Err(e) => {
            // The sync only stores files that load, so this means a changed engine crate.
            tracing::error!(error = %e, %version, "The fit simulator's data file does not load");
            Ok(cached())
        }
    }
}

impl Engine {
    /// Loads `sde.dat` from bytes, for the tests.
    #[cfg(test)]
    pub fn from_bytes(version: &str, bytes: Vec<u8>) -> Result<Engine, String> {
        Ok(Engine::new(
            version.to_string(),
            Sde::new(bytes).map_err(|e| e.to_string())?,
        ))
    }

    fn new(version: String, sde: Sde) -> Engine {
        Engine {
            version,
            sde,
            by_group: OnceLock::new(),
            augments: OnceLock::new(),
        }
    }

    /// Every published skill at level V.
    pub fn all_skills_v(&self) -> BTreeMap<i32, u8> {
        self.sde
            .types()
            .filter(|t| t.category_id() == SKILL_CATEGORY && t.published())
            .map(|t| (t.id(), 5))
            .collect()
    }

    /// Reads a fit from EFT text.
    pub fn load_eft(&self, eft: &str) -> Result<Fit, String> {
        let info = InfoNameSde::new(&self.sde, None).map_err(|e| e.to_string())?;
        esf_format::eft::load_eft(&info, eft).map_err(|e| e.to_string())
    }

    /// A fit set up for simulating: read from EFT, then set up the way EVE sets up an imported
    /// fit, with every published skill at V deciding how many drones go out.
    ///
    /// - Drones or fighters the EFT lists in with the cargo go to their bay. EFT reads a section
    ///   with anything but drones in it as cargo, and fits read from the game put drones, ammo
    ///   and the rest of the hold in one section.
    /// - A module that takes charges and has none loads the one the cargo holds most of, or,
    ///   for a weapon, the most damaging Tech I charge it takes.
    /// - Of a group with a limit on how many can run (two microwarpdrives, say), the first ones
    ///   run; drones launch, the most damaging first, up to what the ship can control.
    pub fn simulation(&self, eft: &str) -> Result<Sim, String> {
        let mut fit = self.load_eft(eft)?;
        for item in fit.items.iter_mut().filter(|i| i.slot == Slot::Cargo) {
            match self.sde.get_type(item.type_id).map(|t| t.category_id()) {
                Some(DRONE_CATEGORY) => {
                    item.slot = Slot::DroneBay;
                    item.state = State::Active;
                }
                Some(FIGHTER_CATEGORY) => item.slot = Slot::FighterBay,
                _ => {}
            }
        }
        let mut charges_of: HashMap<i32, Vec<Choice>> = HashMap::new();
        for i in 0..fit.items.len() {
            if !in_rack(fit.items[i].slot) {
                continue;
            }
            let type_id = fit.items[i].type_id;
            let options = charges_of
                .entry(type_id)
                .or_insert_with(|| self.charges_for(type_id));
            if fit.items[i].charge.is_some() || options.is_empty() {
                continue;
            }
            let in_cargo = fit
                .items
                .iter()
                .filter(|c| c.slot == Slot::Cargo && options.iter().any(|o| o.type_id == c.type_id))
                .max_by_key(|c| c.quantity)
                .map(|c| c.type_id);
            let pick = in_cargo.or_else(|| self.best_tech_one(options));
            fit.items[i].charge = pick.map(|type_id| Charge { type_id });
        }

        fit.character.skills = self.all_skills_v();
        let calc = calculate(&self.sde, &fit, &Options::default());
        let mut set_up = fit.clone();
        esf_format::post_load(&self.sde, &mut set_up);

        // post_load keeps the order of the racks and splits a drone stack it launches part of
        // into the launched drones followed by the rest.
        let rack_states: Vec<State> = set_up
            .items
            .iter()
            .filter(|i| in_rack(i.slot))
            .map(|i| i.state)
            .collect();
        let drones_after: Vec<&FitItem> = set_up
            .items
            .iter()
            .filter(|i| i.slot == Slot::DroneBay)
            .collect();
        // post_load launches fighters a full squadron per tube, stack by stack, into tubes it
        // adds at the end.
        let mut squadrons_out: HashMap<i32, u32> = HashMap::new();
        for i in set_up
            .items
            .iter()
            .filter(|i| matches!(i.slot, Slot::FighterTube(_)) && i.state >= State::Active)
        {
            *squadrons_out.entry(i.type_id).or_default() += 1;
        }
        let (mut rack_n, mut drone_n) = (0, 0);
        let mut base = Vec::new();
        let mut items = Vec::new();
        for (item, result) in fit.items.iter().zip(&calc.items) {
            let Some(slot) = slot_label(item.slot) else {
                continue;
            };
            let mut sim = SimItem {
                name: self.type_name(item.type_id),
                type_id: item.type_id,
                slot,
                quantity: item.quantity,
                state: item.state,
                max_state: result.max_state,
                charge: item.charge.as_ref().map(|c| c.type_id),
                charges: vec![],
                launched: None,
                squadron: None,
            };
            if item.slot == Slot::FighterBay {
                let size = self.squadron_size(item.type_id);
                let left = squadrons_out.entry(item.type_id).or_default();
                let launched = (*left).min(item.quantity.div_ceil(size));
                *left -= launched;
                sim.squadron = Some(size);
                sim.launched = Some(launched);
                sim.state = if launched > 0 {
                    State::Active
                } else {
                    State::Offline
                };
            } else if item.slot == Slot::DroneBay {
                let launched = match drones_after.get(drone_n) {
                    Some(d) if d.quantity == item.quantity => {
                        drone_n += 1;
                        if d.state >= State::Active {
                            item.quantity
                        } else {
                            0
                        }
                    }
                    Some(d) => {
                        drone_n += 2;
                        d.quantity
                    }
                    None => 0,
                };
                sim.launched = Some(launched);
                sim.state = if launched > 0 {
                    State::Active
                } else {
                    State::Offline
                };
            } else {
                let state = rack_states.get(rack_n).copied().unwrap_or(item.state);
                rack_n += 1;
                sim.state = state.min(result.max_state);
                sim.charges = charges_of.get(&item.type_id).cloned().unwrap_or_default();
            }
            base.push(item.clone());
            items.push(sim);
        }
        let mut template = set_up;
        let rest = std::mem::take(&mut template.items)
            .into_iter()
            .filter(|i| slot_label(i.slot).is_none() && !matches!(i.slot, Slot::FighterTube(_)))
            .collect();
        Ok(Sim {
            template,
            base,
            rest,
            items,
        })
    }

    /// A type's own value of an attribute, if it has one.
    fn own(&self, type_id: i32, name: &str) -> Option<f64> {
        let id = self.sde.attribute_name_to_id(name)?;
        self.sde
            .get_type(type_id)?
            .dogma_attributes()?
            .iter()
            .find(|a| a.attribute_id() == id)
            .map(|a| f64::from(a.value()))
    }

    /// Fighters in a full squadron of this type.
    fn squadron_size(&self, type_id: i32) -> u32 {
        (self.own(type_id, "fighterSquadronMaxSize").unwrap_or(1.0) as u32).max(1)
    }

    fn damage(&self, type_id: i32) -> f64 {
        DAMAGE.iter().filter_map(|d| self.own(type_id, d)).sum()
    }

    fn by_group(&self) -> &HashMap<i32, Vec<i32>> {
        self.by_group.get_or_init(|| {
            let mut groups: HashMap<i32, Vec<i32>> = HashMap::new();
            for t in self.sde.types().filter(|t| t.published()) {
                groups.entry(t.group_id()).or_default().push(t.id());
            }
            groups
        })
    }

    /// The charges a module can load, by the rules the engine checks: the charge groups it
    /// names, its charge size and its capacity. Tech I first, then Tech II, then the rest, each
    /// by name.
    pub fn charges_for(&self, module: i32) -> Vec<Choice> {
        let groups: Vec<i32> = CHARGE_GROUPS
            .iter()
            .filter_map(|n| self.own(module, n))
            .map(|g| g as i32)
            .filter(|&g| g != 0)
            .collect();
        let size = self.own(module, "chargeSize");
        let capacity = self
            .sde
            .get_type(module)
            .and_then(|t| t.capacity())
            .map_or(0.0, f64::from);
        let mut found: Vec<(u8, Choice)> = groups
            .iter()
            .flat_map(|g| self.by_group().get(g).into_iter().flatten())
            .filter_map(|&id| {
                let t = self.sde.get_type(id)?;
                if let (Some(want), Some(got)) = (size, self.own(id, "chargeSize"))
                    && want != got
                {
                    return None;
                }
                let volume = t.volume().map_or(0.0, f64::from);
                if capacity > 0.0 && volume > capacity * (1.0 + 1e-9) {
                    return None;
                }
                let rank = match t.meta_group_id() {
                    0 | 1 => 0,
                    2 => 1,
                    _ => 2,
                };
                Some((
                    rank,
                    Choice {
                        type_id: id,
                        name: t.name().to_string(),
                    },
                ))
            })
            .collect();
        found.sort_by(|a, b| (a.0, &a.1.name).cmp(&(b.0, &b.1.name)));
        found.into_iter().map(|(_, c)| c).collect()
    }

    /// The most damaging Tech I charge of `options`; `None` when none of them does damage.
    fn best_tech_one(&self, options: &[Choice]) -> Option<i32> {
        options
            .iter()
            .filter(|c| {
                self.sde
                    .get_type(c.type_id)
                    .is_some_and(|t| t.meta_group_id() <= 1)
            })
            .map(|c| (c.type_id, self.damage(c.type_id)))
            .filter(|(_, d)| *d > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    /// Every published implant and booster in the data, by slot: implants by `implantness`
    /// (1 to 10, and the odd cosmetic slot), boosters by `boosterness` (which takes in
    /// cerebral accelerators and other consumables). Each slot's choices are sorted by name.
    pub fn augments(&self) -> &Augments {
        self.augments.get_or_init(|| {
            let mut implants: BTreeMap<u16, Vec<Choice>> = BTreeMap::new();
            let mut boosters: BTreeMap<u16, Vec<Choice>> = BTreeMap::new();
            for t in self
                .sde
                .types()
                .filter(|t| t.published() && t.category_id() == IMPLANT_CATEGORY)
            {
                let choice = Choice {
                    type_id: t.id(),
                    name: t.name().to_string(),
                };
                if let Some(slot) = self.own(t.id(), "implantness") {
                    implants.entry(slot as u16).or_default().push(choice);
                } else if let Some(slot) = self.own(t.id(), "boosterness") {
                    boosters.entry(slot as u16).or_default().push(choice);
                }
            }
            let slots = |m: BTreeMap<u16, Vec<Choice>>| {
                m.into_iter()
                    .map(|(slot, mut choices)| {
                        choices.sort_by(|a, b| a.name.cmp(&b.name));
                        AugmentSlot { slot, choices }
                    })
                    .collect()
            };
            Augments {
                implants: slots(implants),
                boosters: slots(boosters),
            }
        })
    }

    /// Where an implant or booster goes; `None` for anything else.
    fn augment_slot(&self, type_id: i32) -> Option<Slot> {
        let t = self.sde.get_type(type_id)?;
        if !t.published() || t.category_id() != IMPLANT_CATEGORY {
            return None;
        }
        if let Some(n) = self.own(type_id, "implantness") {
            return u8::try_from(n as i64).ok().map(Slot::Implant);
        }
        self.own(type_id, "boosterness")
            .and_then(|n| u16::try_from(n as i64).ok())
            .map(Slot::Booster)
    }

    /// The implants and boosters of `ids` that can be plugged in together: anything that is
    /// not one is dropped, and of two for the same slot the later one stays.
    pub fn clean_augments(&self, ids: &[i32]) -> Vec<i32> {
        let mut by_slot: Vec<(Slot, i32)> = Vec::new();
        for &id in ids.iter().take(MAX_AUGMENTS) {
            let Some(slot) = self.augment_slot(id) else {
                continue;
            };
            by_slot.retain(|(s, _)| *s != slot);
            by_slot.push((slot, id));
        }
        by_slot.into_iter().map(|(_, id)| id).collect()
    }

    /// The stats of `fit` flown with `skills` and no implants or boosters, for the tests.
    #[cfg(test)]
    pub fn stats(&self, fit: &Fit, skills: &BTreeMap<i32, u8>) -> Stats {
        self.stats_with(fit, skills, &[])
    }

    /// The stats of `fit` flown with `skills` and the implants and boosters of `augments`
    /// (see [`Engine::clean_augments`]). Boosters run without side effects.
    pub fn stats_with(&self, fit: &Fit, skills: &BTreeMap<i32, u8>, augments: &[i32]) -> Stats {
        let mut fit = fit.clone();
        fit.character.skills = skills.clone();
        for id in self.clean_augments(augments) {
            if let Some(slot) = self.augment_slot(id) {
                fit.items.push(FitItem {
                    type_id: id,
                    slot,
                    quantity: 1,
                    state: State::Active,
                    charge: None,
                    mutation: None,
                    fighter_abilities: None,
                    booster_side_effects: Default::default(),
                    spool: None,
                });
            }
        }
        let calc = calculate(
            &self.sde,
            &fit,
            &Options {
                validate: true,
                ..Options::default()
            },
        );
        self.read_stats(&fit, &calc)
    }

    /// A type's attribute before anything changes it, for the tests.
    #[cfg(test)]
    fn base(&self, type_id: i32, name: &str) -> f64 {
        if name == "mass" {
            // Mass is a field of the type, not one of its dogma attributes.
            return f64::from(
                self.sde
                    .get_type(type_id)
                    .and_then(|t| t.mass())
                    .expect(name),
            );
        }
        let id = self.sde.attribute_name_to_id(name).expect(name);
        self.sde
            .get_type(type_id)
            .and_then(|t| t.dogma_attributes())
            .and_then(|attrs| attrs.iter().find(|a| a.attribute_id() == id))
            .map(|a| f64::from(a.value()))
            .or_else(|| {
                self.sde
                    .get_dogma_attribute(id)
                    .map(|a| f64::from(a.default_value()))
            })
            .expect(name)
    }

    fn attr(&self, calc: &Calculation, name: &str) -> Option<f64> {
        let id = self.sde.attribute_name_to_id(name)?;
        calc.ship.attributes.get(&id).map(|a| a.value)
    }

    fn read_stats(&self, fit: &Fit, calc: &Calculation) -> Stats {
        let a = |name: &str| self.attr(calc, name).unwrap_or(0.0);
        let launched: u32 = fit
            .items
            .iter()
            .zip(&calc.items)
            .filter(|(i, r)| i.slot == Slot::DroneBay && r.state >= State::Active)
            .map(|(i, _)| i.quantity)
            .sum();
        let max_drones = self
            .sde
            .attribute_name_to_id("maxActiveDrones")
            .and_then(|id| calc.character.attributes.get(&id))
            .map_or(0.0, |a| a.value);
        // EVE counts only the fighters still in the bay against it, not the squadrons out in
        // space; the engine counts them all, so the bay is worked out here.
        let in_bay: f64 = fit
            .items
            .iter()
            .filter(|i| i.slot == Slot::FighterBay)
            .map(|i| {
                let volume = self.sde.get_type(i.type_id).and_then(|t| t.volume());
                volume.map_or(0.0, f64::from) * f64::from(i.quantity)
            })
            .sum();
        let fighter_bay = Use {
            used: in_bay,
            total: a("fighterCapacity"),
        };
        let rate = |hp: &str, ehp: &str| Rate {
            hp: a(hp),
            ehp: a(ehp),
        };
        let resists = |names: [&str; 4]| names.map(|n| 1.0 - self.attr(calc, n).unwrap_or(1.0));
        let layer = |hp: &str, ehp: &str, names: [&str; 4]| Layer {
            hp: a(hp),
            ehp: a(ehp),
            resists: resists(names),
        };
        let scan_resolution = a("scanResolution");
        let depletes_in = a("capacitorDepletesIn");
        let max_targets = self
            .attr(calc, "maxTargets")
            .unwrap_or_else(|| a("maxLockedTargets"));
        let mut problems: Vec<String> = calc
            .violations
            .iter()
            .flatten()
            // The fighter bay is worked out below. Cargo is left out: a fit's cargo list is a
            // suggestion, and one copied from EVE can list more than the hold takes.
            .filter(|v| {
                !matches!(
                    v.rule,
                    Rule::Resource {
                        resource: Resource::FighterBay | Resource::CargoBay,
                        ..
                    }
                )
            })
            .filter_map(|v| self.problem(fit, v.target, &v.rule))
            .collect();
        if fighter_bay.used > fighter_bay.total * (1.0 + 1e-9) {
            problems.push(format!(
                "{} over the limit: {} of {} used",
                resource_name(Resource::FighterBay),
                round(fighter_bay.used),
                round(fighter_bay.total)
            ));
        }
        Stats {
            dps: a("damagePerSecondWithoutReload"),
            drone_dps: a("droneDamagePerSecond"),
            fighter_dps: a("fighterDamagePerSecond"),
            volley: a("damageAlpha"),
            ehp: a("ehp"),
            shield: layer(
                "shieldCapacity",
                "shieldEhp",
                [
                    "shieldEmDamageResonance",
                    "shieldThermalDamageResonance",
                    "shieldKineticDamageResonance",
                    "shieldExplosiveDamageResonance",
                ],
            ),
            armor: layer(
                "armorHP",
                "armorEhp",
                [
                    "armorEmDamageResonance",
                    "armorThermalDamageResonance",
                    "armorKineticDamageResonance",
                    "armorExplosiveDamageResonance",
                ],
            ),
            hull: layer(
                "hp",
                "hullEhp",
                [
                    "emDamageResonance",
                    "thermalDamageResonance",
                    "kineticDamageResonance",
                    "explosiveDamageResonance",
                ],
            ),
            repairs: Repairs {
                shield_boost: rate("shieldBoostRate", "shieldEffectiveBoostRate"),
                armor: rate("armorRepairRate", "armorEffectiveRepairRate"),
                hull: rate("hullRepairRate", "hullEffectiveRepairRate"),
                passive_shield: rate(
                    "passiveShieldRechargeRate",
                    "passiveShieldEffectiveRechargeRate",
                ),
            },
            capacitor: a("capacitorCapacity"),
            capacitor_recharge: a("rechargeRate") / 1000.0,
            // The engine gives a negative "depletes in" when the capacitor is stable.
            capacitor_stable: (depletes_in < 0.0).then(|| a("capacitorStablePercentage")),
            capacitor_lasts: (depletes_in >= 0.0).then_some(depletes_in),
            max_velocity: a("maxVelocity"),
            align_time: a("alignTime"),
            signature_radius: a("signatureRadius"),
            lock_range: a("maxTargetRange"),
            scan_resolution,
            max_targets,
            ship_max_targets: a("maxLockedTargets"),
            lock_times: LOCK_TARGETS.map(|sig| lock_time(scan_resolution, sig)),
            cpu: Use {
                used: a("cpuLoad"),
                total: a("cpuOutput"),
            },
            powergrid: Use {
                used: a("powerLoad"),
                total: a("powerOutput"),
            },
            calibration: Use {
                used: a("upgradeLoad"),
                total: a("upgradeCapacity"),
            },
            drones: Use {
                used: f64::from(launched),
                total: max_drones,
            },
            drone_bandwidth: Use {
                used: a("droneBandwidthLoad"),
                total: a("droneBandwidth"),
            },
            fighter_tubes: Use {
                used: a("fighterTubesUsed"),
                total: a("fighterTubes"),
            },
            fighter_bay,
            problems,
        }
    }

    fn type_name(&self, type_id: i32) -> String {
        self.sde
            .get_type(type_id)
            .map(|t| t.name().to_string())
            .unwrap_or_else(|| format!("Type {type_id}"))
    }

    /// A fitting rule the fit breaks, in words. Missing skills are left out: the fit panel
    /// already lists them per character.
    fn problem(&self, fit: &Fit, target: Target, rule: &Rule) -> Option<String> {
        let item = match target {
            Target::Ship => None,
            Target::Item { index } => fit.items.get(index).map(|i| self.type_name(i.type_id)),
            Target::Charge { index } => fit
                .items
                .get(index)
                .and_then(|i| i.charge.as_ref())
                .map(|c| self.type_name(c.type_id)),
        };
        let item = item.unwrap_or_else(|| "The ship".into());
        Some(match rule {
            Rule::Skill { .. } | Rule::NotASkill { .. } => return None,
            Rule::Resource {
                resource,
                used,
                available,
            } => format!(
                "{} over the limit: {} of {} used",
                resource_name(*resource),
                round(*used),
                round(*available)
            ),
            Rule::Slots {
                slot,
                used,
                available,
            } => format!(
                "{}: {used} used, the ship has {available}",
                slot_name(*slot)
            ),
            Rule::MaxGroup { allowed, .. } => {
                format!("{item}: only {allowed} of its kind can run at once")
            }
            Rule::MaxType { allowed, .. } => format!("{item}: at most {allowed} can be fitted"),
            Rule::ChargeGroup | Rule::ChargeSize { .. } => {
                format!("{item}: the module can't load this charge")
            }
            Rule::RigSize { .. } => format!("{item}: wrong rig size for this ship"),
            _ => format!("{item}: can't be fitted to this ship"),
        })
    }
}

fn round(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

fn resource_name(r: Resource) -> &'static str {
    match r {
        Resource::Cpu => "CPU",
        Resource::Powergrid => "Powergrid",
        Resource::Calibration => "Calibration",
        Resource::DroneBay => "Drone bay",
        Resource::DroneBandwidth => "Drone bandwidth",
        Resource::LaunchedDrones => "Drones in space",
        Resource::FighterBay => "Fighter bay",
        Resource::CargoBay => "Cargo",
        Resource::ChargeCapacity => "Charge capacity",
        Resource::FighterTubes => "Fighter tubes",
        Resource::LightFighterTubes => "Light fighter tubes",
        Resource::SupportFighterTubes => "Support fighter tubes",
        Resource::HeavyFighterTubes => "Heavy fighter tubes",
    }
}

fn slot_name(s: SlotKind) -> &'static str {
    match s {
        SlotKind::High => "High slots",
        SlotKind::Medium => "Mid slots",
        SlotKind::Low => "Low slots",
        SlotKind::Rig => "Rig slots",
        SlotKind::Subsystem => "Subsystem slots",
        SlotKind::Service => "Service slots",
        SlotKind::Turret => "Turret hardpoints",
        SlotKind::Launcher => "Launcher hardpoints",
    }
}

fn in_rack(slot: Slot) -> bool {
    matches!(
        slot,
        Slot::High(_)
            | Slot::Medium(_)
            | Slot::Low(_)
            | Slot::Rig(_)
            | Slot::Subsystem(_)
            | Slot::Service(_)
    )
}

/// The fit page's name for where an item sits; `None` for what it can't change (cargo,
/// implants).
fn slot_label(slot: Slot) -> Option<&'static str> {
    Some(match slot {
        Slot::High(_) => "high",
        Slot::Medium(_) => "mid",
        Slot::Low(_) => "low",
        Slot::Rig(_) => "rig",
        Slot::Subsystem(_) => "subsystem",
        Slot::Service(_) => "service",
        Slot::DroneBay => "drone",
        Slot::FighterBay => "fighter",
        _ => return None,
    })
}

/// A charge a module can load.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Choice {
    pub type_id: i32,
    pub name: String,
}

/// One implant or booster slot and what can go in it.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct AugmentSlot {
    pub slot: u16,
    pub choices: Vec<Choice>,
}

/// Every implant and booster a pilot can fly with, by slot.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Augments {
    pub implants: Vec<AugmentSlot>,
    /// Boosters, cerebral accelerators and other consumables.
    pub boosters: Vec<AugmentSlot>,
}

/// A module or drone stack of a simulated fit, as the fit page shows it.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct SimItem {
    pub name: String,
    pub type_id: i32,
    /// high, mid, low, rig, subsystem, service, drone or fighter.
    pub slot: &'static str,
    pub quantity: u32,
    /// offline, online, active or overload. For drones: active when any are in space.
    pub state: State,
    /// The highest state the module can reach.
    pub max_state: State,
    pub charge: Option<i32>,
    /// The charges it can load; empty for a module that takes none.
    pub charges: Vec<Choice>,
    /// Drones: how many of the stack are in space. Fighters: how many squadrons are.
    pub launched: Option<u32>,
    /// Fighters only: how many make a full squadron.
    pub squadron: Option<u32>,
}

/// What the fit page asks for one item, index-parallel to [`Sim::items`]. A module takes
/// `state` and `charge` (`None` unloads it); a drone stack takes `launched` drones, a fighter
/// stack `launched` squadrons.
#[derive(Deserialize, Debug, Clone, Default)]
pub struct Setting {
    #[serde(default)]
    pub state: Option<State>,
    #[serde(default)]
    pub charge: Option<i32>,
    #[serde(default)]
    pub launched: Option<u32>,
}

/// A fit set up for simulating; see [`Engine::simulation`].
#[derive(Debug, Clone)]
pub struct Sim {
    /// The ship, mode and the rest, without items.
    template: Fit,
    /// The fit's own item for each of `items`.
    base: Vec<FitItem>,
    /// Items the page can't change: cargo.
    rest: Vec<FitItem>,
    pub items: Vec<SimItem>,
}

impl Sim {
    /// Takes the page's settings. A state above what a module can reach is lowered to it, a
    /// charge the module can't load unloads it, and a drone count is held to the stack.
    pub fn apply(&mut self, settings: &[Setting]) -> Result<(), String> {
        if settings.len() != self.items.len() {
            return Err(format!(
                "The fit has {} modules and drone stacks; {} settings were sent",
                self.items.len(),
                settings.len()
            ));
        }
        for (item, s) in self.items.iter_mut().zip(settings) {
            if item.launched.is_some() {
                let most = match item.squadron {
                    Some(size) => item.quantity.div_ceil(size),
                    None => item.quantity,
                };
                let n = s.launched.unwrap_or(0).min(most);
                item.launched = Some(n);
                item.state = if n > 0 { State::Active } else { State::Offline };
            } else {
                if let Some(state) = s.state {
                    item.state = state.min(item.max_state);
                }
                item.charge = s
                    .charge
                    .filter(|c| item.charges.iter().any(|o| o.type_id == *c));
            }
        }
        Ok(())
    }

    /// The fit as set.
    pub fn fit(&self) -> Fit {
        let mut fit = self.template.clone();
        let mut tube: u8 = 0;
        for (item, sim) in self.base.iter().zip(&self.items) {
            let mut it = item.clone();
            match (sim.launched, sim.squadron) {
                // Each squadron in space takes the next tube, full or with what is left.
                (Some(n), Some(size)) => {
                    let mut left = item.quantity;
                    for _ in 0..n {
                        if left == 0 {
                            break;
                        }
                        let mut squad = it.clone();
                        squad.slot = Slot::FighterTube(tube);
                        squad.quantity = left.min(size);
                        squad.state = State::Active;
                        left -= squad.quantity;
                        tube = tube.saturating_add(1);
                        fit.items.push(squad);
                    }
                    if left > 0 {
                        it.quantity = left;
                        it.state = State::Offline;
                        fit.items.push(it);
                    }
                }
                (None, _) => {
                    it.state = sim.state;
                    it.charge = sim.charge.map(|type_id| Charge { type_id });
                    fit.items.push(it);
                }
                (Some(n), None) => {
                    let n = n.min(item.quantity);
                    if n > 0 {
                        let mut out = it.clone();
                        out.quantity = n;
                        out.state = State::Active;
                        fit.items.push(out);
                    }
                    if n < item.quantity {
                        it.quantity -= n;
                        it.state = State::Offline;
                        fit.items.push(it);
                    }
                }
            }
        }
        fit.items.extend(self.rest.iter().cloned());
        fit
    }
}

/// Seconds to lock a target, EVE's formula: 40000 / (scan resolution × asinh(signature)²).
/// Pure.
pub fn lock_time(scan_resolution: f64, signature: f64) -> f64 {
    if scan_resolution <= 0.0 || signature <= 0.0 {
        return 0.0;
    }
    40_000.0 / (scan_resolution * signature.asinh().powi(2))
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
pub struct Use {
    pub used: f64,
    pub total: f64,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Layer {
    pub hp: f64,
    pub ehp: f64,
    /// EM, thermal, kinetic, explosive; 0.0 to 1.0.
    pub resists: [f64; 4],
}

/// Hit points a second.
#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
pub struct Rate {
    pub hp: f64,
    /// Against even damage, after resists.
    pub ehp: f64,
}

/// What the running repair modules and the shield's own recharge put back, a second.
#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
pub struct Repairs {
    pub shield_boost: Rate,
    pub armor: Rate,
    pub hull: Rate,
    /// The shield's own recharge at its best, around 25% of the shield.
    pub passive_shield: Rate,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Stats {
    /// Everything that deals damage: turrets, launchers, smartbombs, drones, fighters.
    pub dps: f64,
    pub drone_dps: f64,
    pub fighter_dps: f64,
    pub volley: f64,
    pub ehp: f64,
    pub shield: Layer,
    pub armor: Layer,
    pub hull: Layer,
    pub repairs: Repairs,
    pub capacitor: f64,
    /// Seconds.
    pub capacitor_recharge: f64,
    /// Percent the capacitor settles at, when stable.
    pub capacitor_stable: Option<f64>,
    /// Seconds until empty with everything running, when not stable.
    pub capacitor_lasts: Option<f64>,
    pub max_velocity: f64,
    pub align_time: f64,
    pub signature_radius: f64,
    pub lock_range: f64,
    pub scan_resolution: f64,
    /// What the character can lock with these skills, at most what the ship can.
    pub max_targets: f64,
    /// What the ship can lock, as EVE's fitting window shows it.
    pub ship_max_targets: f64,
    /// Seconds, against [`LOCK_TARGETS`].
    pub lock_times: [f64; 3],
    pub cpu: Use,
    pub powergrid: Use,
    pub calibration: Use,
    /// Drones in space, against how many the character can control.
    pub drones: Use,
    pub drone_bandwidth: Use,
    /// Squadrons in space, against the ship's tubes.
    pub fighter_tubes: Use,
    /// What the fighters left in the bay take up, in m³.
    pub fighter_bay: Use,
    /// Fitting rules the fit breaks with these skills.
    pub problems: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_time_follows_eves_formula() {
        // 660 mm scan resolution against a 35 m frigate: 40000 / (660 * asinh(35)^2).
        let t = lock_time(660.0, 35.0);
        assert!(
            (t - 40_000.0 / (660.0 * 4.248_699_f64.powi(2))).abs() < 0.01,
            "{t}"
        );
        // Bigger signatures lock faster.
        assert!(lock_time(660.0, 400.0) < lock_time(660.0, 35.0));
        assert_eq!(lock_time(0.0, 35.0), 0.0);
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!(round(130.0), "130");
        assert_eq!(round(42.97), "43");
        assert_eq!(round(184.25), "184.2");
    }

    /// Known-value tests. They need EVEShip.fit's `sde.dat`: set `SOVREL_ESF_SDE` to its path
    /// (CI downloads the pinned `@eveshipfit/sde` package). Without it they are skipped.
    /// Expected numbers are worked out by hand from the items' base attributes and the
    /// published skill bonuses, not taken from the engine.
    mod known_values {
        use super::super::*;
        use std::sync::OnceLock;

        fn engine() -> Option<&'static Engine> {
            static ENGINE: OnceLock<Option<Engine>> = OnceLock::new();
            ENGINE
                .get_or_init(|| {
                    let path = std::env::var("SOVREL_ESF_SDE").ok()?;
                    let bytes = std::fs::read(&path).expect("SOVREL_ESF_SDE is not readable");
                    Some(Engine::from_bytes("test", bytes).expect("sde.dat does not load"))
                })
                .as_ref()
        }

        fn close(got: f64, want: f64, what: &str) {
            let tolerance = (want.abs() * 1e-4).max(1e-3);
            assert!(
                (got - want).abs() <= tolerance,
                "{what}: got {got}, want {want}"
            );
        }

        const RIFTER: i32 = 587;
        const AUTOCANNON: i32 = 2889;
        const EMP: i32 = 21898;
        const VEXOR: i32 = 626;
        const HAMMERHEAD: i32 = 2185;
        const CARACAL: i32 = 621;
        const LSE: i32 = 3841;

        fn none() -> BTreeMap<i32, u8> {
            BTreeMap::new()
        }

        /// EHP of one layer against an even damage profile.
        fn layer_ehp(e: &Engine, ship: i32, hp: &str, res: [&str; 4]) -> f64 {
            let avg: f64 = res.iter().map(|r| e.base(ship, r)).sum::<f64>() / 4.0;
            e.base(ship, hp) / avg
        }

        const SHIELD_RES: [&str; 4] = [
            "shieldEmDamageResonance",
            "shieldThermalDamageResonance",
            "shieldKineticDamageResonance",
            "shieldExplosiveDamageResonance",
        ];
        const ARMOR_RES: [&str; 4] = [
            "armorEmDamageResonance",
            "armorThermalDamageResonance",
            "armorKineticDamageResonance",
            "armorExplosiveDamageResonance",
        ];
        const HULL_RES: [&str; 4] = [
            "emDamageResonance",
            "thermalDamageResonance",
            "kineticDamageResonance",
            "explosiveDamageResonance",
        ];

        #[test]
        fn bare_rifter_without_skills_is_its_base_attributes() {
            let Some(e) = engine() else { return };
            let fit = e.load_eft("[Rifter, Bare]").unwrap();
            let s = e.stats(&fit, &none());
            close(s.max_velocity, e.base(RIFTER, "maxVelocity"), "speed");
            close(s.shield.hp, e.base(RIFTER, "shieldCapacity"), "shield");
            close(s.armor.hp, e.base(RIFTER, "armorHP"), "armor");
            close(s.hull.hp, e.base(RIFTER, "hp"), "hull");
            close(s.cpu.total, e.base(RIFTER, "cpuOutput"), "cpu");
            close(
                s.powergrid.total,
                e.base(RIFTER, "powerOutput"),
                "powergrid",
            );
            close(
                s.capacitor,
                e.base(RIFTER, "capacitorCapacity"),
                "capacitor",
            );
            close(s.lock_range, e.base(RIFTER, "maxTargetRange"), "lock range");
            close(
                s.scan_resolution,
                e.base(RIFTER, "scanResolution"),
                "scan res",
            );
            close(
                s.shield.resists[0],
                1.0 - e.base(RIFTER, SHIELD_RES[0]),
                "shield em",
            );
            let ehp = layer_ehp(e, RIFTER, "shieldCapacity", SHIELD_RES)
                + layer_ehp(e, RIFTER, "armorHP", ARMOR_RES)
                + layer_ehp(e, RIFTER, "hp", HULL_RES);
            close(s.ehp, ehp, "ehp");
            // Align time to 75% of top speed: ln(4) × agility × mass / 10^6.
            let align = 4f64.ln() * e.base(RIFTER, "agility") * e.base(RIFTER, "mass") / 1e6;
            close(s.align_time, align, "align");
            assert_eq!(s.dps, 0.0);
            assert!(s.problems.is_empty(), "{:?}", s.problems);
        }

        #[test]
        fn bare_rifter_with_all_skills_v() {
            let Some(e) = engine() else { return };
            let fit = e.load_eft("[Rifter, Bare]").unwrap();
            let s = e.stats(&fit, &e.all_skills_v());
            // Navigation, Shield Management, Hull Upgrades, Mechanics, CPU Management,
            // Power Grid Management, Capacitor Management, Long Range Targeting: +5% a level.
            let v = 1.25;
            close(s.max_velocity, e.base(RIFTER, "maxVelocity") * v, "speed");
            close(s.shield.hp, e.base(RIFTER, "shieldCapacity") * v, "shield");
            close(s.armor.hp, e.base(RIFTER, "armorHP") * v, "armor");
            close(s.hull.hp, e.base(RIFTER, "hp") * v, "hull");
            close(s.cpu.total, e.base(RIFTER, "cpuOutput") * v, "cpu");
            close(
                s.powergrid.total,
                e.base(RIFTER, "powerOutput") * v,
                "powergrid",
            );
            close(
                s.capacitor,
                e.base(RIFTER, "capacitorCapacity") * v,
                "capacitor",
            );
            close(
                s.lock_range,
                e.base(RIFTER, "maxTargetRange") * v,
                "lock range",
            );
            // Capacitor Systems Operation: -5% recharge time a level.
            close(
                s.capacitor_recharge,
                e.base(RIFTER, "rechargeRate") / 1000.0 * 0.75,
                "recharge",
            );
            // Evasive Maneuvering -5% and Spaceship Command -2% agility a level.
            let align =
                4f64.ln() * e.base(RIFTER, "agility") * 0.75 * 0.9 * e.base(RIFTER, "mass") / 1e6;
            close(s.align_time, align, "align");
            // A bare hull never runs its capacitor dry.
            assert!(s.capacitor_stable.is_some() && s.capacitor_lasts.is_none());
        }

        const GUNS: &str = "[Rifter, Guns]


                            200mm AutoCannon II, Republic Fleet EMP S
                            200mm AutoCannon II, Republic Fleet EMP S
                            200mm AutoCannon II, Republic Fleet EMP S
";

        fn charge_damage(e: &Engine, type_id: i32) -> f64 {
            [
                "emDamage",
                "explosiveDamage",
                "kineticDamage",
                "thermalDamage",
            ]
            .iter()
            .map(|d| e.base(type_id, d))
            .sum()
        }

        #[test]
        fn rifter_autocannons_with_only_the_hull_skill() {
            let Some(e) = engine() else { return };
            let fit = e.load_eft(GUNS).unwrap();
            // Minmatar Frigate I: the hull's -7.5% rate of fire (shipBonusMF) once.
            let s = e.stats(&fit, &BTreeMap::from([(3329, 1)]));
            let volley = 3.0 * charge_damage(e, EMP) * e.base(AUTOCANNON, "damageMultiplier");
            close(s.volley, volley, "volley");
            let cycle = e.base(AUTOCANNON, "speed") / 1000.0 * (1.0 - 0.075);
            close(s.dps, volley / cycle, "dps");
        }

        #[test]
        fn broken_fitting_rules_are_listed() {
            let Some(e) = engine() else { return };
            // One low-slot module more than the hull has, two of a one-per-ship group, and a
            // 1600mm plate far beyond a frigate's powergrid.
            let lows = e.base(RIFTER, "lowSlots") as usize;
            let mut eft = String::from(
                "[Rifter, Broken]
Damage Control II
Damage Control II
",
            );
            eft.push_str(
                "1600mm Steel Plates II
",
            );
            eft.push_str(
                &"Gyrostabilizer II
"
                .repeat(lows + 1 - 3),
            );
            let fit = e.load_eft(&eft).unwrap();
            let s = e.stats(&fit, &e.all_skills_v());
            let has = |start: &str| s.problems.iter().any(|p| p.starts_with(start));
            let slots = format!("Low slots: {} used, the ship has {lows}", lows + 1);
            assert!(has(&slots), "{:?}", s.problems);
            assert!(has("Powergrid over the limit"), "{:?}", s.problems);
            assert!(has("Damage Control II: "), "{:?}", s.problems);
        }

        #[test]
        fn rifter_autocannons_with_all_skills_v() {
            let Some(e) = engine() else { return };
            let fit = e.load_eft(GUNS).unwrap();
            let s = e.stats(&fit, &e.all_skills_v());
            // Damage: Small Projectile Turret +5%, Surgical Strike +3%, Small Projectile
            // Specialization +2% a level.
            let damage = e.base(AUTOCANNON, "damageMultiplier") * 1.25 * 1.15 * 1.10;
            let volley = 3.0 * charge_damage(e, EMP) * damage;
            close(s.volley, volley, "volley");
            // Rate of fire: Gunnery -2%, Rapid Firing -4%, Minmatar Frigate -7.5% a level.
            let cycle = e.base(AUTOCANNON, "speed") / 1000.0 * 0.9 * 0.8 * (1.0 - 0.375);
            close(s.dps, volley / cycle, "dps");
            assert!(s.problems.is_empty(), "{:?}", s.problems);
        }

        #[test]
        fn vexor_drones_with_only_the_hull_skill() {
            let Some(e) = engine() else { return };
            let fit = e
                .load_eft(
                    "[Vexor, Drones]




Hammerhead II x5
",
                )
                .unwrap();
            // Gallente Cruiser I: the hull's +10% drone damage (shipBonusGC2) once.
            let s = e.stats(&fit, &BTreeMap::from([(3332, 1)]));
            let one = charge_damage(e, HAMMERHEAD) * e.base(HAMMERHEAD, "damageMultiplier") * 1.1
                / (e.base(HAMMERHEAD, "speed") / 1000.0);
            close(s.drone_dps, 5.0 * one, "drone dps");
            // The total includes the drones; this fit has nothing else.
            close(s.dps, s.drone_dps, "total dps");
            assert!(e.base(VEXOR, "droneBandwidth") >= 50.0);
        }

        #[test]
        fn caracal_shield_extender_without_skills() {
            let Some(e) = engine() else { return };
            let fit = e
                .load_eft("[Caracal, Buffer]\n\nLarge Shield Extender II\n")
                .unwrap();
            let s = e.stats(&fit, &none());
            close(
                s.shield.hp,
                e.base(CARACAL, "shieldCapacity") + e.base(LSE, "capacityBonus"),
                "shield",
            );
            close(
                s.signature_radius,
                e.base(CARACAL, "signatureRadius") + e.base(LSE, "signatureRadiusAdd"),
                "signature",
            );
        }

        /// A Kronos the way a fit read from the game comes in: guns without ammo, and the
        /// drones in one section with the cargo.
        const KRONOS: &str = "[Kronos, Sim]
Magnetic Field Stabilizer II
Magnetic Field Stabilizer II
Magnetic Field Stabilizer II
Large Armor Repairer II
Reactive Armor Hardener
Multispectrum Energized Membrane II
Tracking Enhancer II

Large Micro Jump Drive
Tracking Computer II
Tracking Computer II
Sensor Booster II

425mm Railgun II
425mm Railgun II
425mm Railgun II
425mm Railgun II
Bastion Module I
Large EMP Smartbomb II

Large Hybrid Burst Aerator I
Large Hybrid Collision Accelerator I

Hammerhead II x5
Caldari Navy Antimatter Charge L x2000
";

        fn type_id(e: &Engine, name: &str) -> i32 {
            e.sde
                .types()
                .find(|t| t.name() == name)
                .map(|t| t.id())
                .expect(name)
        }

        fn index_of(sim: &Sim, name: &str) -> usize {
            sim.items.iter().position(|i| i.name == name).expect(name)
        }

        #[test]
        fn a_fit_from_the_game_loads_its_ammo_and_launches_its_drones() {
            let Some(e) = engine() else { return };
            let sim = e.simulation(KRONOS).unwrap();
            let antimatter = type_id(e, "Caldari Navy Antimatter Charge L");
            let rails: Vec<&SimItem> = sim
                .items
                .iter()
                .filter(|i| i.name == "425mm Railgun II")
                .collect();
            assert_eq!(rails.len(), 4);
            for r in &rails {
                assert_eq!(r.charge, Some(antimatter), "ammo from the cargo");
                assert!(r.charges.iter().any(|c| c.name == "Antimatter Charge L"));
                assert!(r.charges.iter().all(|c| !c.name.ends_with(" M")));
                assert_eq!(r.max_state, State::Overload);
            }
            let bastion = &sim.items[index_of(&sim, "Bastion Module I")];
            assert_eq!(bastion.state, State::Active);
            // Scripts are left for the pilot to choose.
            let tc = &sim.items[index_of(&sim, "Tracking Computer II")];
            assert!(!tc.charges.is_empty() && tc.charge.is_none());
            let drones = &sim.items[index_of(&sim, "Hammerhead II")];
            assert_eq!((drones.slot, drones.launched), ("drone", Some(5)));

            let s = e.stats(&sim.fit(), &e.all_skills_v());
            assert!(s.drone_dps > 0.0);
            assert!(s.dps > 1000.0 + s.drone_dps, "{}", s.dps);
            // Raw hit points per layer, +25% from Shield Management, Hull Upgrades and
            // Mechanics at V: 9,125 / 10,625 / 11,125 in EVE.
            let kronos = type_id(e, "Kronos");
            close(
                s.shield.hp,
                e.base(kronos, "shieldCapacity") * 1.25,
                "shield",
            );
            close(s.armor.hp, e.base(kronos, "armorHP") * 1.25, "armor");
            close(s.hull.hp, e.base(kronos, "hp") * 1.25, "hull");
            close(s.shield.hp, 9125.0, "shield as in EVE");
            close(s.armor.hp, 10625.0, "armor as in EVE");
            close(s.hull.hp, 11125.0, "hull as in EVE");
            close(s.drones.total, 5.0, "Drones V");
        }

        #[test]
        fn settings_change_what_is_simulated() {
            let Some(e) = engine() else { return };
            let all_v = e.all_skills_v();
            let mut sim = e.simulation(KRONOS).unwrap();
            let before = e.stats(&sim.fit(), &all_v);
            let mut settings: Vec<Setting> = sim
                .items
                .iter()
                .map(|i| Setting {
                    state: Some(i.state),
                    charge: i.charge,
                    launched: i.launched,
                })
                .collect();
            assert!(sim.apply(&settings[1..]).is_err(), "one setting short");

            // Bastion off, guns empty, drones in the bay.
            let bastion = index_of(&sim, "Bastion Module I");
            settings[bastion].state = Some(State::Offline);
            for (i, item) in sim.items.iter().enumerate() {
                if item.name == "425mm Railgun II" {
                    settings[i].charge = None;
                }
                if item.launched.is_some() {
                    settings[i].launched = Some(0);
                }
            }
            sim.apply(&settings).unwrap();
            let after = e.stats(&sim.fit(), &all_v);
            assert_eq!(after.drone_dps, 0.0);
            assert_eq!(after.drones.used, 0.0);
            assert!(after.dps < before.dps / 10.0, "only the smartbomb is left");
            assert!(after.armor.resists[0] < before.armor.resists[0]);
            assert!(after.max_velocity > 0.0 && before.max_velocity == 0.0);

            // A state past what the module can reach is lowered; a charge it can't load
            // unloads it.
            settings[bastion].state = Some(State::Overload);
            let rail = index_of(&sim, "425mm Railgun II");
            settings[rail].charge = Some(type_id(e, "Antimatter Charge M"));
            let drones = index_of(&sim, "Hammerhead II");
            settings[drones].launched = Some(99);
            sim.apply(&settings).unwrap();
            assert_eq!(sim.items[bastion].state, State::Active);
            assert_eq!(sim.items[rail].charge, None);
            assert_eq!(sim.items[drones].launched, Some(5));
        }

        /// A doctrine Kronos as it was stored from the game, checked against EVE's own fitting
        /// window with every skill that matters for these numbers at V.
        const LANCER: &str = "[Kronos, Lancer]
Shadow Serpentis Damage Control
Dark Blood Large Armor Repairer
Imperial Navy Multispectrum Energized Membrane
Imperial Navy Multispectrum Energized Membrane
Magnetic Field Stabilizer II
Magnetic Field Stabilizer II
Magnetic Field Stabilizer II

Imperial Navy Cap Recharger
Republic Fleet Large Cap Battery
'Marketeer' Tracking Computer
'Marketeer' Tracking Computer
Large Micro Jump Drive

'Notos' Compact Large Proton Smartbomb
425mm Railgun II
425mm Railgun II
425mm Railgun II
425mm Railgun II
Bastion Module I
Improved Cloaking Device II

Large Capacitor Control Circuit II
Large Capacitor Control Circuit II

Infiltrator II x5
Praetor I x2
Acolyte II x5
Javelin L x4108
Spike L x6323
Caldari Navy Antimatter Charge L x9620
Tracking Speed Script x2
";

        #[test]
        fn a_stored_kronos_matches_eves_fitting_window() {
            let Some(e) = engine() else { return };
            let sim = e.simulation(LANCER).unwrap();
            let named = |n: &str| &sim.items[index_of(&sim, n)];
            // The ammo the cargo holds most of, the cloak only online next to Bastion, and the
            // two Praetors filling the bandwidth.
            assert_eq!(
                named("425mm Railgun II").charge,
                Some(type_id(e, "Caldari Navy Antimatter Charge L"))
            );
            assert_eq!(named("Improved Cloaking Device II").state, State::Online);
            assert_eq!(named("Bastion Module I").state, State::Active);
            assert_eq!(named("Praetor I").launched, Some(2));
            assert_eq!(named("Infiltrator II").launched, Some(0));
            assert_eq!(named("Acolyte II").launched, Some(0));

            let s = e.stats(&sim.fit(), &e.all_skills_v());
            // EVE: 84 drone DPS from the two Praetors.
            close(s.drone_dps.round(), 84.0, "drone dps");
            close(s.shield.hp, 9125.0, "shield");
            close(s.armor.hp, 10625.0, "armor");
            close(s.hull.hp, 11125.0, "hull");
            close(s.capacitor, 12275.0, "capacitor");
            close((s.align_time * 100.0).round() / 100.0, 10.25, "align");
            close(s.lock_range, 146_250.0, "lock range");
            close(s.scan_resolution, 120.0, "scan resolution");
            close(s.signature_radius, 1050.0, "signature");
            close(s.cpu.used, 695.0, "cpu");
            close(s.cpu.total, 725.0, "cpu total");
            close(s.powergrid.used, 12_296.0, "powergrid");
            close(s.powergrid.total, 17_500.0, "powergrid total");
            assert!(s.problems.is_empty(), "{:?}", s.problems);
        }

        /// A doctrine Thanatos as it was stored from the game: fighters listed with the cargo.
        const THANATOS: &str = "[Thanatos, Carrier]
Damage Control II
Corpum C-Type Multispectrum Energized Membrane
Corpum C-Type Multispectrum Energized Membrane
Capital Armor Repairer II
Drone Damage Amplifier II
Drone Damage Amplifier II

Federation Navy Omnidirectional Tracking Link
Federation Navy Omnidirectional Tracking Link
Capital Capacitor Booster II
Drone Navigation Computer II
Drone Navigation Computer II

Integrated Sensor Array
Fighter Support Unit I
Fighter Support Unit I
Fighter Support Unit I
Armor Command Burst II

Capital Auxiliary Nano Pump II
Capital Auxiliary Nano Pump II
Capital Auxiliary Nano Pump I




Targeting Range Script x2
Tracking Speed Script x4
Optimal Range Script x2
Armor Reinforcement Charge x1200
Armor Energizing Charge x900
Rapid Repair Charge x1500
Navy Cap Booster 3200 x14
Scan Resolution Script x2
Sensor Booster II x2
Heavy Gremlin Compact Energy Neutralizer x1

Siren I x26
Equite I x44
";

        #[test]
        fn a_stored_thanatos_launches_its_fighters_like_eve() {
            let Some(e) = engine() else { return };
            let all_v = e.all_skills_v();
            let mut sim = e.simulation(THANATOS).unwrap();
            let siren = index_of(&sim, "Siren I");
            let equite = index_of(&sim, "Equite I");
            // Four tubes: two squadrons of each, as EVE launches them.
            assert_eq!(sim.items[siren].slot, "fighter");
            assert_eq!(
                (sim.items[siren].launched, sim.items[siren].squadron),
                (Some(2), Some(3))
            );
            assert_eq!(
                (sim.items[equite].launched, sim.items[equite].squadron),
                (Some(2), Some(12))
            );

            let s = e.stats(&sim.fit(), &all_v);
            close(s.fighter_tubes.used, 4.0, "tubes used");
            close(s.fighter_tubes.total, 4.0, "tubes");
            // EVE: 76,000 m³ in the bay; the squadrons in space don't count.
            close(s.fighter_bay.used, 76_000.0, "fighter bay");
            assert!(s.problems.is_empty(), "{:?}", s.problems);
            assert!(s.fighter_dps > 0.0);
            close(s.dps, s.fighter_dps, "all the damage is the fighters'");
            // EVE's fitting window shows the ship's 14; all skills V lock 12.
            close(s.ship_max_targets, 14.0, "ship max targets");
            close(s.max_targets, 12.0, "max targets");
            // The capital armour repairer runs; nothing repairs shield or hull.
            assert!(s.repairs.armor.hp > 1000.0, "{:?}", s.repairs);
            assert!(s.repairs.armor.ehp > s.repairs.armor.hp);
            assert_eq!(s.repairs.shield_boost.hp, 0.0);
            assert_eq!(s.repairs.hull.hp, 0.0);
            assert!(s.repairs.passive_shield.hp > 0.0);

            // Three Equite squadrons and one Siren: half as much fighter damage again.
            let mut settings: Vec<Setting> = sim
                .items
                .iter()
                .map(|i| Setting {
                    state: Some(i.state),
                    charge: i.charge,
                    launched: i.launched,
                })
                .collect();
            settings[equite].launched = Some(3);
            settings[siren].launched = Some(1);
            sim.apply(&settings).unwrap();
            let more = e.stats(&sim.fit(), &all_v);
            close(
                more.fighter_dps,
                s.fighter_dps * 1.5,
                "three Equite squadrons",
            );
            assert!(more.problems.is_empty(), "{:?}", more.problems);

            // More squadrons than the stack holds are held to it; more than the tubes show.
            settings[equite].launched = Some(9);
            sim.apply(&settings).unwrap();
            assert_eq!(sim.items[equite].launched, Some(4));
            let over = e.stats(&sim.fit(), &all_v);
            assert!(
                over.problems
                    .iter()
                    .any(|p| p.contains("fighter tubes over the limit")
                        || p.starts_with("Fighter tubes over the limit")),
                "{:?}",
                over.problems
            );
        }

        /// A Caiman as EVE's fitting window copies it: launchers without charges, ammo, cap
        /// charges and fighters listed with the rest of the hold.
        const CAIMAN: &str = "[Caiman, The Feeder]
Caldari Navy Ballistic Control System
Caldari Navy Ballistic Control System
Caldari Navy Ballistic Control System
Imperial Navy Drone Damage Amplifier
Imperial Navy Drone Damage Amplifier

CONCORD Capital Shield Extender
Capital F-RX Compact Capacitor Booster
Dark Blood Capital Capacitor Booster
Dread Guristas Multispectrum Shield Hardener
CONCORD Capital Shield Booster
Dread Guristas Shield Boost Amplifier
Dread Guristas Shield Boost Amplifier

Siege Module II
Fighter Support Unit II
TE-2100 Ample XL Torpedo Launcher
TE-2100 Ample XL Torpedo Launcher
TE-2100 Ample XL Torpedo Launcher

Capital Ancillary Current Router II
Capital EM Shield Reinforcer II
Capital Thermal Shield Reinforcer II




Guristas Nova XL Torpedo x600
Navy Cap Booster 3200 x31
Guristas Scourge XL Torpedo x597
Guristas Inferno XL Torpedo x600
Guristas Mjolnir XL Torpedo x702

Dragonfly I x27
Firbolg I x23
";

        /// Checked against EVE's fitting window for the same ship in siege with two Firbolg
        /// squadrons out, flown by a pilot with four skills at IV and a Mid-grade Nirvana set
        /// plus an EG-603. Everything matches but the launchers (see the design doc).
        #[test]
        fn a_sieged_caiman_matches_eve() {
            let Some(e) = engine() else { return };
            let mut sim = e.simulation(CAIMAN).unwrap();
            // The torpedoes the hold has most of; two Firbolg squadrons, as EVE had out.
            let launcher = index_of(&sim, "TE-2100 Ample XL Torpedo Launcher");
            assert_eq!(
                sim.items[launcher].charge,
                Some(type_id(e, "Guristas Mjolnir XL Torpedo"))
            );
            let mut settings: Vec<Setting> = sim
                .items
                .iter()
                .map(|i| Setting {
                    state: Some(i.state),
                    charge: i.charge,
                    launched: i.launched,
                })
                .collect();
            settings[index_of(&sim, "Dragonfly I")].launched = Some(0);
            settings[index_of(&sim, "Firbolg I")].launched = Some(2);
            sim.apply(&settings).unwrap();
            let fit = sim.fit();

            let all_v = e.all_skills_v();
            let s = e.stats(&fit, &all_v);
            // Without the EG-603 the fit is 508 MW over.
            assert_eq!(
                s.problems,
                vec!["Powergrid over the limit: 791133 of 790625 used".to_string()]
            );
            // Siege: XL torpedoes at triple damage and a fifth of the launch time.
            close(s.volley, 105_807.07, "volley");
            close(s.dps - s.fighter_dps, 7_506.9, "launcher dps");
            close(s.fighter_dps, 2_666.9, "fighter dps");
            close(s.ehp, 1_602_562.69, "ehp");
            close(s.shield.hp, 330_250.0, "shield");
            close(s.armor.hp, 134_750.0, "armor");
            close(s.hull.hp, 187_500.0, "hull");
            let pct = |r: [f64; 4]| r.map(|x| (x * 1000.0).round() / 10.0);
            assert_eq!(pct(s.shield.resists), [65.2, 72.2, 70.0, 75.0]);
            assert_eq!(pct(s.armor.resists), [50.0, 45.0, 25.0, 10.0]);
            close(s.capacitor, 72_250.0, "capacitor");
            assert!(s.capacitor_stable.is_some(), "capacitor stable");
            close(s.repairs.shield_boost.hp, 6_277.54, "shield boost");
            close(s.lock_range, 143_750.0, "lock range");
            close(s.max_targets, 7.0, "max targets");
            // EVE's fitting window drops the fraction: 93 mm.
            close(s.scan_resolution, 93.75, "scan resolution");
            close(s.signature_radius, 14_024.05, "signature");
            close(s.align_time, 254.02, "align");
            close(s.powergrid.total, 790_625.0, "powergrid");
            close(s.cpu.total, 1_325.0, "cpu");
            close(s.calibration.used, 300.0, "calibration");
            close(s.fighter_tubes.used, 2.0, "tubes");
            close(s.fighter_bay.total, 50_000.0, "fighter bay");

            // The pilot EVE showed has Caldari Dreadnought, Fighters, Fighter Hangar Management
            // and a 5%-a-level agility skill (Advanced Spaceship Command, Capital Ships or
            // Evasive Maneuvering) at IV.
            let mut iv = all_v.clone();
            for name in [
                "Caldari Dreadnought",
                "Fighters",
                "Fighter Hangar Management",
                "Advanced Spaceship Command",
            ] {
                iv.insert(type_id(e, name), 4);
            }
            // And Mid-grade Nirvana Alpha to Epsilon in slots 1 to 5, 'Squire' Power Grid
            // Management EG-603 in slot 6.
            let implants: Vec<i32> = [
                "Mid-grade Nirvana Alpha",
                "Mid-grade Nirvana Beta",
                "Mid-grade Nirvana Gamma",
                "Mid-grade Nirvana Delta",
                "Mid-grade Nirvana Epsilon",
                "Inherent Implants 'Squire' Power Grid Management EG-603",
            ]
            .map(|n| type_id(e, n))
            .to_vec();
            assert_eq!(e.clean_augments(&implants), implants);
            let t = e.stats_with(&fit, &iv, &implants);
            assert!(t.problems.is_empty(), "{:?}", t.problems);
            // EVE: align 270.96 s, fighter bay 48,000 m³, fighters 2,560.2 DPS.
            close(
                (t.align_time * 100.0).round() / 100.0,
                270.96,
                "align at IV",
            );
            close(t.fighter_bay.total, 48_000.0, "fighter bay at IV");
            close(t.fighter_dps, 2_560.2, "fighters at IV");
            // EVE: 64 / 71 / 69 / 74.
            assert_eq!(pct(t.shield.resists), [63.5, 70.8, 68.5, 73.8]);
            // EVE: shield 417,620, powergrid 814,343.8, EHP 1,832,079. The Nirvana set raises
            // shield HP; the EG-603 adds 3% powergrid.
            close(t.shield.hp, 417_628.13, "shield with implants");
            close(t.powergrid.total, 814_343.75, "powergrid with implants");
            close(t.ehp.round(), 1_832_080.0, "ehp with implants");
            // EVE shows 7,859.6 for the launchers (10,419.8 in all); the engine's matches a
            // hand calculation from the items' attributes. Kept here so a change shows.
            close(t.dps - t.fighter_dps, 7_506.9, "launchers at IV");

            // Two of the same slot: the later one stays; anything else is dropped.
            let alpha = type_id(e, "Mid-grade Nirvana Alpha");
            let high = type_id(e, "High-grade Nirvana Alpha");
            assert_eq!(
                e.clean_augments(&[alpha, high, type_id(e, "Ballistic Control System II")]),
                vec![high]
            );
            let catalog = e.augments();
            assert!(
                catalog
                    .implants
                    .iter()
                    .any(|s| s.slot == 1 && s.choices.iter().any(|c| c.type_id == alpha))
            );
            assert!(catalog.boosters.iter().any(|s| {
                s.choices
                    .iter()
                    .any(|c| c.name == "Standard Cerebral Accelerator")
            }));
        }

        #[test]
        fn unknown_items_are_reported() {
            let Some(e) = engine() else { return };
            assert!(e.load_eft("[Rifter, X]\nNo Such Module II").is_err());
        }
    }
}
