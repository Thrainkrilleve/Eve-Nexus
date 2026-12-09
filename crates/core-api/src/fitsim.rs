// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Fit simulator (docs/design/fit-simulator.md): ship stats for a doctrine fit, worked out by
//! EVEShip.fit's dogma engine (`esf-dogma-engine`, MIT) from the fit's EFT text and a set of
//! skills.
//!
//! - **Data:** `sde.dat` from `sde_dogma_file`, which the SDE sync fills. It is loaded once and
//!   kept in memory; a new stored version is loaded on the next request that sees it.
//! - **Fit:** the stored EFT text, read by the engine's EFT importer, which puts modules in the
//!   states EVE would (weapons, propulsion and hardeners running).
//! - **Stats:** read from the engine's attributes by name, including the ones EVEShip.fit adds
//!   (DPS, volley, EHP, align time, capacitor stability).

use esf_data::{InfoNameSde, Sde};
use esf_dogma_engine::{Calculation, Fit, Options, Resource, Rule, SlotKind, Target, calculate};
use serde::Serialize;
use sqlx::PgPool;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use tokio::sync::Mutex;

/// Skills are category 16 in the SDE.
const SKILL_CATEGORY: i32 = 16;
/// Signature radii the lock times are shown against: frigate, cruiser, battleship.
pub const LOCK_TARGETS: [f64; 3] = [35.0, 125.0, 400.0];

/// The engine's data, loaded.
pub struct Engine {
    pub version: String,
    sde: Sde,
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
            let engine = Arc::new(Engine { version, sde });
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
        Ok(Engine {
            version: version.to_string(),
            sde: Sde::new(bytes).map_err(|e| e.to_string())?,
        })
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

    /// The stats of `fit` flown with `skills`.
    pub fn stats(&self, fit: &Fit, skills: &BTreeMap<i32, u8>) -> Stats {
        let mut fit = fit.clone();
        fit.character.skills = skills.clone();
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
        Stats {
            dps: a("damagePerSecondWithoutReload"),
            drone_dps: a("droneDamagePerSecond"),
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
            problems: calc
                .violations
                .iter()
                .flatten()
                .filter_map(|v| self.problem(fit, v.target, &v.rule))
                .collect(),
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
        _ => "Fighter tubes",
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

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Stats {
    /// Everything that deals damage: turrets, launchers, smartbombs, drones, fighters.
    pub dps: f64,
    pub drone_dps: f64,
    pub volley: f64,
    pub ehp: f64,
    pub shield: Layer,
    pub armor: Layer,
    pub hull: Layer,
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
    pub max_targets: f64,
    /// Seconds, against [`LOCK_TARGETS`].
    pub lock_times: [f64; 3],
    pub cpu: Use,
    pub powergrid: Use,
    pub calibration: Use,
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

        #[test]
        fn unknown_items_are_reported() {
            let Some(e) = engine() else { return };
            assert!(e.load_eft("[Rifter, X]\nNo Such Module II").is_err());
        }
    }
}
