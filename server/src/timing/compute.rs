//! Le calcul : temps actif, temps total et fournées d'une variante pour les masses d'un créneau. Une personne seule
//! en cuisine, dans l'ordre écrit.

use std::collections::HashMap;

use super::{
    BatchCount, Cut, FillRule, IngredientPrep, StepTime, Timing, TimingSource, Use, Vessel, rates,
};
use crate::{
    types::{IngredientState, Unit},
    units,
};

/// Express : 15 minutes actives au plus.
pub const EXPRESS_MAX_MIN: i16 = 15;

/// Une ligne de la recette, à l'échelle du créneau.
#[derive(Clone, Debug)]
pub struct LineMass {
    pub code: String,
    pub state: IngredientState,
    pub optional: bool,
    /// Masse en kilos, quand elle est connue.
    pub kg: Option<f64>,
    /// Nombre de pièces, quand la ligne se compte en pièces.
    pub pieces: Option<f64>,
    pub prep: IngredientPrep,
}

impl LineMass {
    /// Une ligne dont la quantité (`qty`, déjà à l'échelle du créneau) est convertie en kilos et en pièces.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        code: &str,
        state: IngredientState,
        optional: bool,
        qty: Option<f64>,
        unit: Unit,
        piece_g: Option<f32>,
        density: Option<f32>,
        prep: IngredientPrep,
    ) -> Self {
        let kg =
            qty.and_then(|q| units::grams(q as f32, unit, piece_g, density).map(|g| g / 1000.0));
        let pieces = qty.filter(|_| unit == Unit::Piece);
        Self {
            code: code.to_owned(),
            state,
            optional,
            kg,
            pieces,
            prep,
        }
    }
}

/// Une phase : son décalage (−1 : la veille) et les temps de ses gestes, ou le sien s'il n'y a pas de gestes.
#[derive(Clone, Debug)]
pub struct PhaseTime {
    pub day_offset: i16,
    pub times: Vec<StepTime>,
}

/// Temps saisis d'une variante sans données de temps.
pub fn entered(active_min: i16, total_min: i16) -> Timing {
    Timing {
        active_min,
        total_min,
        prep_min: 0,
        eve_active_min: 0,
        express: active_min <= EXPRESS_MAX_MIN,
        batches: Vec::new(),
        source: TimingSource::Entered,
        complete: true,
    }
}

fn minutes(seconds: f64) -> i16 {
    (seconds / 60.0 - 1e-6)
        .ceil()
        .clamp(0.0, f64::from(i16::MAX)) as i16
}

struct Acc<'a> {
    lines: &'a [LineMass],
    fill: &'a HashMap<Vessel, FillRule>,
    pace: f64,
    complete: bool,
    prep_s: f64,
    batches: Vec<BatchCount>,
}

impl<'a> Acc<'a> {
    /// Lignes non facultatives d'un code.
    fn lines<'b>(&self, code: &'b str) -> impl Iterator<Item = &'a LineMass> + use<'a, 'b> {
        self.lines
            .iter()
            .filter(move |l| l.code == code && !l.optional)
    }

    /// Secondes de découpe d'une coupe, rythme du foyer compris.
    /// Somme d'une grandeur (pièces, kilos) des lignes citées ; une ligne qui n'en a pas rend le calcul incomplet.
    fn sum(&mut self, codes: &[String], of: impl Fn(&LineMass) -> Option<f64>) -> f64 {
        let mut total = 0.0;
        for code in codes {
            for line in self.lines(code) {
                match of(line) {
                    Some(v) => total += v,
                    None => self.complete = false,
                }
            }
        }
        total
    }

    fn cut_s(&mut self, code: &str, cut: Cut, shape_g: Option<f32>) -> f64 {
        let mut seconds = 0.0;
        let mut complete = true;
        for line in self.lines(code) {
            if cut == Cut::Shape {
                match (line.kg, shape_g) {
                    (Some(kg), Some(g)) => {
                        seconds += (kg * 1000.0 / f64::from(g)).ceil() * rates::SHAPE_S_PER_PIECE
                    }
                    _ => complete = false,
                }
                continue;
            }
            // Acheté prêt : ni parage ni coupe.
            if line.state != IngredientState::Fresh {
                continue;
            }
            if let (Some(pieces), Some(each)) = (line.pieces, line.prep.prep_s_per_piece) {
                seconds += pieces.ceil() * f64::from(each);
                continue;
            }
            match line.kg {
                Some(kg) => {
                    let trim = f64::from(line.prep.trim_s_per_kg.unwrap_or(0.0));
                    let hardness = f64::from(line.prep.hardness.unwrap_or(1.0));
                    seconds += (trim + rates::cut_s_per_kg(cut) * hardness) * kg;
                }
                None => complete = false,
            }
        }
        self.complete &= complete;
        seconds * self.pace
    }

    /// Nombre de fournées d'une cuisson.
    fn batch_count(
        &mut self,
        vessel: Vessel,
        use_: Use,
        codes: &[String],
        liquid_ml: Option<i32>,
    ) -> i32 {
        let mut kg = 0.0;
        let mut swells = false;
        for code in codes {
            for line in self.lines(code) {
                swells |= line.prep.swells;
                match line.kg {
                    Some(k) => kg += k,
                    None => self.complete = false,
                }
            }
        }
        let (mut fill_l, mut max_fill_l, mut liquid_missing_ml) = (None, None, None);
        let count = if use_ == Use::Fill {
            let litres = kg * rates::LITRES_PER_KG + f64::from(liquid_ml.unwrap_or(0)) / 1000.0;
            let rule = self
                .fill
                .get(&vessel)
                .copied()
                .or(rates::default_fill(vessel));
            match rule {
                Some(r) => {
                    let max = if swells {
                        r.max_fill_swelling_l
                    } else {
                        r.max_fill_l
                    };
                    fill_l = Some(litres as f32);
                    max_fill_l = Some(max as f32);
                    liquid_missing_ml = match (liquid_ml, r.min_liquid_ml) {
                        (Some(have), Some(min)) if f64::from(have) < min => {
                            Some((min - f64::from(have)).ceil() as i32)
                        }
                        _ => None,
                    };
                    (litres / max - 1e-9).ceil()
                }
                None => 1.0,
            }
        } else {
            match rates::capacity_kg(vessel, use_) {
                Some(cap) => (kg / cap - 1e-9).ceil(),
                None => 1.0,
            }
        };
        let count = count.max(1.0) as i32;
        self.batches.push(BatchCount {
            vessel,
            use_,
            count,
            fill_l,
            max_fill_l,
            liquid_missing_ml,
        });
        count
    }

    /// Secondes actives et d'attente d'un geste, et ses options (`background`, `join`).
    fn step(&mut self, time: &StepTime) -> (f64, f64, bool, bool) {
        match time {
            StepTime::Fixed {
                active_s,
                wait_s,
                background,
                join,
                per_piece_s,
                per_kg_s,
                lines,
                ..
            } => {
                let mut active = f64::from(*active_s);
                if let Some(s) = per_piece_s {
                    active += f64::from(*s) * self.sum(lines, |l| l.pieces);
                }
                if let Some(s) = per_kg_s {
                    active += f64::from(*s) * self.sum(lines, |l| l.kg);
                }
                (active, f64::from(*wait_s), *background, *join)
            }
            StepTime::Prep { cuts } => {
                let seconds: f64 = cuts
                    .iter()
                    .map(|c| self.cut_s(&c.ingredient, c.cut, c.shape_g))
                    .sum();
                self.prep_s += seconds;
                (seconds, 0.0, false, false)
            }
            StepTime::Batch {
                vessel,
                use_,
                ingredients,
                liquid_ml,
                active_s,
                wait_s,
                background,
                join,
            } => {
                let n = f64::from(self.batch_count(*vessel, *use_, ingredients, *liquid_ml));
                (
                    f64::from(*active_s) * n,
                    f64::from(*wait_s) * n,
                    *background,
                    *join,
                )
            }
        }
    }
}

/// Temps d'une variante pour les masses du créneau. `pace` : rythme du foyer, appliqué à la découpe seulement ;
/// `boxes` : boîtes du lendemain à remplir ; `fill` : règles des cuves (celles du code à défaut).
pub fn compute(
    phases: &[PhaseTime],
    lines: &[LineMass],
    pace: f32,
    boxes: i32,
    fill: &HashMap<Vessel, FillRule>,
) -> Timing {
    let mut acc = Acc {
        lines,
        fill,
        pace: f64::from(pace),
        complete: true,
        prep_s: 0.0,
        batches: Vec::new(),
    };
    // Horloge de la personne, actif cumulé, fins des minuteurs en fond, actif des phases faites à l'avance.
    let mut clock = 0.0;
    let mut active = 0.0;
    let mut timers: Vec<f64> = Vec::new();
    let mut eve = 0.0;
    for phase in phases {
        for time in &phase.times {
            let (a, w, background, join) = acc.step(time);
            if phase.day_offset < 0 {
                eve += a;
                continue;
            }
            if join {
                clock = timers.iter().copied().fold(clock, f64::max);
            }
            clock += a;
            active += a;
            if background {
                timers.push(clock + w);
            } else {
                clock += w;
            }
        }
    }
    let end = timers.iter().copied().fold(clock, f64::max);
    let total = end + rates::SERVE_S + rates::BOX_S * f64::from(boxes.max(0));
    let active_min = minutes(active);
    Timing {
        active_min,
        total_min: minutes(total).max(active_min),
        prep_min: minutes(acc.prep_s),
        eve_active_min: minutes(eve),
        express: active_min <= EXPRESS_MAX_MIN,
        batches: acc.batches,
        source: TimingSource::Computed,
        complete: acc.complete,
    }
}

/// Le temps calculé d'un geste (ou d'une phase sans gestes), au barème seul : le rythme du foyer n'y est pas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub active_s: f64,
    pub wait_s: f64,
    /// Le minuteur tourne pendant les gestes suivants : l'attente ne retient pas à l'écran.
    pub background: bool,
    /// Une découpe : le rythme du foyer s'y applique.
    pub prep: bool,
}

impl Screen {
    /// Ce qu'on reste devant le geste : l'actif (découpe au rythme `pace`), et l'attente si elle retient.
    pub fn expected_s(&self, pace: f64) -> f64 {
        let active = if self.prep {
            self.active_s * pace
        } else {
            self.active_s
        };
        if self.background {
            active
        } else {
            active + self.wait_s
        }
    }
}

/// Le temps de chaque geste de chaque phase, au barème seul, pour les masses du créneau.
pub fn screens(
    phases: &[PhaseTime],
    lines: &[LineMass],
    fill: &HashMap<Vessel, FillRule>,
) -> Vec<Vec<Screen>> {
    let mut acc = Acc {
        lines,
        fill,
        pace: 1.0,
        complete: true,
        prep_s: 0.0,
        batches: Vec::new(),
    };
    phases
        .iter()
        .map(|p| {
            p.times
                .iter()
                .map(|t| {
                    let (active_s, wait_s, background, _) = acc.step(t);
                    Screen {
                        active_s,
                        wait_s,
                        background,
                        prep: matches!(t, StepTime::Prep { .. }),
                    }
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::CutLine;

    fn prep(trim: f32, piece: Option<f32>, hardness: f32) -> IngredientPrep {
        IngredientPrep {
            trim_s_per_kg: Some(trim),
            prep_s_per_piece: piece,
            hardness: Some(hardness),
            swells: false,
        }
    }

    fn grams(code: &str, g: f64, p: IngredientPrep) -> LineMass {
        LineMass::new(
            code,
            IngredientState::Fresh,
            false,
            Some(g),
            Unit::G,
            None,
            None,
            p,
        )
    }

    fn fixed(active_s: i32, wait_s: i32, background: bool, join: bool) -> StepTime {
        StepTime::fixed(active_s, wait_s, background, join)
    }

    fn pieces(code: &str, n: f64) -> LineMass {
        LineMass::new(
            code,
            IngredientState::Fresh,
            false,
            Some(n),
            Unit::Piece,
            Some(60.0),
            None,
            IngredientPrep::default(),
        )
    }

    /// Casser les œufs : 30 s, plus 20 s par œuf ; à 8 portions d'un œuf, 190 s.
    #[test]
    fn oeufs_au_nombre() {
        let eggs = StepTime::Fixed {
            active_s: 30,
            wait_s: 0,
            background: false,
            join: false,
            per_piece_s: Some(20),
            per_kg_s: None,
            lines: vec!["egg".into()],
            once: false,
        };
        let t = run(&[day(vec![eggs.clone()])], &[pieces("egg", 8.0)]);
        assert_eq!(t.active_min, 4, "30 + 8 × 20 = 190 s");
        assert!(t.complete);
        let t = run(&[day(vec![eggs])], &[pieces("egg", 2.0)]);
        assert_eq!(t.active_min, 2, "30 + 2 × 20 = 70 s");
    }

    /// Égoutter, mélanger : au kilo des lignes citées ; une ligne sans masse rend le calcul incomplet.
    #[test]
    fn fixe_au_kilo() {
        let mix = StepTime::Fixed {
            active_s: 0,
            wait_s: 0,
            background: false,
            join: false,
            per_piece_s: None,
            per_kg_s: Some(120),
            lines: vec!["pasta".into(), "salt".into()],
            once: false,
        };
        let salt = LineMass::new(
            "salt",
            IngredientState::Fresh,
            false,
            None,
            Unit::G,
            None,
            None,
            IngredientPrep::default(),
        );
        let t = run(
            &[day(vec![mix])],
            &[grams("pasta", 2000.0, IngredientPrep::default()), salt],
        );
        assert_eq!(t.active_min, 4, "2 kg × 120 s");
        assert!(!t.complete);
    }

    fn cut(code: &str, cut: Cut) -> CutLine {
        CutLine {
            ingredient: code.into(),
            cut,
            shape_g: None,
        }
    }

    fn batch(vessel: Vessel, use_: Use, codes: &[&str], active_s: i32, wait_s: i32) -> StepTime {
        StepTime::Batch {
            vessel,
            use_,
            ingredients: codes.iter().map(|c| (*c).to_owned()).collect(),
            liquid_ml: None,
            active_s,
            wait_s,
            background: false,
            join: false,
        }
    }

    fn day(times: Vec<StepTime>) -> PhaseTime {
        PhaseTime {
            day_offset: 0,
            times,
        }
    }

    fn run(phases: &[PhaseTime], lines: &[LineMass]) -> Timing {
        compute(phases, lines, 1.0, 0, &HashMap::new())
    }

    /// Le wok porc et chou vert du menu du 20 décembre 2026, à 8 portions (4 au dîner, 4 boîtes) : annoncé
    /// 15 min actives, il en a pris bien plus.
    #[test]
    fn wok_du_21_decembre() {
        let lines = vec![
            grams("pork", 1200.0, prep(0.0, None, 1.1)),
            grams("chou_vert", 600.0, prep(180.0, None, 1.0)),
            grams("carrot", 480.0, prep(300.0, None, 1.0)),
            LineMass::new(
                "legumes_pour_wok",
                IngredientState::Frozen,
                false,
                Some(1000.0),
                Unit::G,
                None,
                None,
                IngredientPrep::default(),
            ),
            LineMass::new(
                "garlic",
                IngredientState::Fresh,
                false,
                Some(3.0),
                Unit::Piece,
                Some(5.0),
                None,
                prep(0.0, Some(30.0), 1.0),
            ),
            LineMass::new(
                "gingembre",
                IngredientState::Fresh,
                false,
                Some(1.0),
                Unit::Piece,
                Some(40.0),
                None,
                prep(0.0, Some(90.0), 1.0),
            ),
        ];
        let phases = vec![
            day(vec![
                fixed(30, 600, true, false),
                StepTime::Prep {
                    cuts: vec![cut("chou_vert", Cut::Fine)],
                },
                StepTime::Prep {
                    cuts: vec![cut("carrot", Cut::Grate), cut("pork", Cut::Fine)],
                },
                StepTime::Prep {
                    cuts: vec![cut("garlic", Cut::Fine), cut("gingembre", Cut::Grate)],
                },
            ]),
            day(vec![
                fixed(60, 180, false, true),
                fixed(30, 480, true, false),
            ]),
            day(vec![
                batch(Vessel::Wok, Use::Sear, &["pork"], 150, 0),
                batch(Vessel::Wok, Use::Toss, &["legumes_pour_wok"], 360, 0),
                batch(Vessel::Wok, Use::Toss, &["chou_vert", "carrot"], 180, 0),
                fixed(60, 0, false, false),
            ]),
        ];
        let t = compute(&phases, &lines, 1.0, 4, &HashMap::new());
        assert!((43..=50).contains(&t.active_min), "{t:?}");
        assert!((50..=60).contains(&t.total_min), "{t:?}");
        assert!(!t.express);
        assert!(t.complete);
        assert_eq!(t.batches[0].count, 3, "porc saisi en trois fournées");
        assert_eq!(t.source, TimingSource::Computed);
    }

    #[test]
    fn four_ne_grandit_pas() {
        let phases = vec![day(vec![
            StepTime::Prep {
                cuts: vec![cut("carrot", Cut::Slice)],
            },
            fixed(0, 1200, false, false),
        ])];
        let four = run(&phases, &[grams("carrot", 400.0, prep(300.0, None, 1.0))]);
        let eight = run(&phases, &[grams("carrot", 800.0, prep(300.0, None, 1.0))]);
        assert_eq!(four.prep_min * 2, eight.prep_min);
        assert_eq!(eight.total_min - eight.active_min, 20 + 3);
        assert_eq!(four.total_min - four.active_min, 20 + 3);
    }

    #[test]
    fn fournees_selon_contenance() {
        let phases = vec![day(vec![batch(Vessel::Wok, Use::Sear, &["pork"], 120, 0)])];
        let one = run(&phases, &[grams("pork", 400.0, IngredientPrep::default())]);
        let three = run(&phases, &[grams("pork", 1200.0, IngredientPrep::default())]);
        assert_eq!(one.batches[0].count, 1);
        assert_eq!(three.batches[0].count, 3);
        assert_eq!(three.active_min, 6);
    }

    #[test]
    fn cookeo_plein() {
        let lentils = IngredientPrep {
            swells: true,
            ..IngredientPrep::default()
        };
        let mut fill = StepTime::Batch {
            vessel: Vessel::Cookeo6l,
            use_: Use::Fill,
            ingredients: vec!["lentil".into(), "carrot".into()],
            liquid_ml: Some(1300),
            active_s: 60,
            wait_s: 900,
            background: false,
            join: false,
        };
        // 600 g de lentilles et 400 g de carottes, 1,3 l d'eau : 2,45 l, sous les 3 l de ce qui gonfle.
        let lines = |l: f64, c: f64| {
            vec![
                LineMass::new(
                    "lentil",
                    IngredientState::Dried,
                    false,
                    Some(l),
                    Unit::G,
                    None,
                    None,
                    lentils,
                ),
                grams("carrot", c, IngredientPrep::default()),
            ]
        };
        let ok = run(&[day(vec![fill.clone()])], &lines(600.0, 400.0));
        assert_eq!(ok.batches[0].count, 1);
        if let StepTime::Batch { liquid_ml, .. } = &mut fill {
            *liquid_ml = Some(2600);
        }
        let full = run(&[day(vec![fill])], &lines(1200.0, 800.0));
        assert_eq!(full.batches[0].count, 2);
        // 2 kg × 1,15 + 2,6 l = 4,9 l, pour 3 l (les lentilles gonflent).
        assert!(
            (full.batches[0].fill_l.unwrap() - 4.9).abs() < 1e-3,
            "{full:?}"
        );
        assert_eq!(full.batches[0].max_fill_l, Some(3.0));
        assert_eq!(full.batches[0].liquid_missing_ml, None);
    }

    #[test]
    fn cookeo_sans_assez_de_liquide() {
        let fill = StepTime::Batch {
            vessel: Vessel::Cookeo6l,
            use_: Use::Fill,
            ingredients: vec!["carrot".into()],
            liquid_ml: Some(100),
            active_s: 60,
            wait_s: 600,
            background: false,
            join: false,
        };
        let t = run(
            &[day(vec![fill])],
            &[grams("carrot", 500.0, IngredientPrep::default())],
        );
        assert_eq!(t.batches[0].liquid_missing_ml, Some(150), "250 ml au moins");
        let wok = run(
            &[day(vec![batch(Vessel::Wok, Use::Sear, &["carrot"], 60, 0)])],
            &[grams("carrot", 500.0, IngredientPrep::default())],
        );
        assert_eq!(wok.batches[0].fill_l, None, "le wok se compte en masse");
    }

    #[test]
    fn minuteur_en_fond() {
        let lines = [grams("carrot", 1000.0, prep(300.0, None, 1.0))];
        let cutting = StepTime::Prep {
            cuts: vec![cut("carrot", Cut::Slice)],
        };
        let background = run(
            &[day(vec![fixed(0, 600, true, false), cutting.clone()])],
            &lines,
        );
        let blocking = run(&[day(vec![fixed(0, 600, false, false), cutting])], &lines);
        assert_eq!(background.total_min, 10 + 3);
        assert_eq!(blocking.total_min, 20 + 3);
    }

    #[test]
    fn masse_inconnue_incomplet() {
        let unknown = LineMass::new(
            "onion",
            IngredientState::Fresh,
            false,
            Some(2.0),
            Unit::Piece,
            None,
            None,
            IngredientPrep::default(),
        );
        let t = run(
            &[day(vec![StepTime::Prep {
                cuts: vec![cut("onion", Cut::Fine)],
            }])],
            &[unknown],
        );
        assert!(!t.complete);
        assert_eq!(t.prep_min, 0);
    }

    #[test]
    fn facultatif_hors_du_temps() {
        let mut feta = grams("feta", 500.0, prep(600.0, None, 1.0));
        feta.optional = true;
        let t = run(
            &[day(vec![StepTime::Prep {
                cuts: vec![cut("feta", Cut::Dice)],
            }])],
            &[feta],
        );
        assert_eq!(t.active_min, 0);
        assert!(t.complete);
    }

    #[test]
    fn forme_prete_sans_decoupe() {
        let frozen = LineMass::new(
            "broccoli",
            IngredientState::Frozen,
            false,
            Some(1200.0),
            Unit::G,
            None,
            None,
            prep(300.0, None, 1.0),
        );
        let t = run(
            &[day(vec![StepTime::Prep {
                cuts: vec![cut("broccoli", Cut::Rough)],
            }])],
            &[frozen],
        );
        assert_eq!(t.prep_min, 0);
    }

    #[test]
    fn boulettes_a_la_piece() {
        let t = run(
            &[day(vec![StepTime::Prep {
                cuts: vec![CutLine {
                    ingredient: "minced_beef".into(),
                    cut: Cut::Shape,
                    shape_g: Some(75.0),
                }],
            }])],
            &[grams("minced_beef", 1200.0, IngredientPrep::default())],
        );
        // 16 boulettes × 20 s.
        assert_eq!(t.prep_min, 6);
    }

    #[test]
    fn rythme_sur_la_decoupe() {
        let phases = vec![day(vec![
            StepTime::Prep {
                cuts: vec![cut("carrot", Cut::Slice)],
            },
            fixed(0, 1200, false, false),
        ])];
        let lines = [grams("carrot", 1000.0, prep(300.0, None, 1.0))];
        let usual = compute(&phases, &lines, 1.0, 0, &HashMap::new());
        let slow = compute(&phases, &lines, 1.5, 0, &HashMap::new());
        assert_eq!(usual.prep_min, 10);
        assert_eq!(slow.prep_min, 15);
        assert_eq!(
            slow.total_min - slow.active_min,
            usual.total_min - usual.active_min
        );
    }

    #[test]
    fn veille_a_part() {
        let phases = vec![
            PhaseTime {
                day_offset: -1,
                times: vec![StepTime::Prep {
                    cuts: vec![cut("carrot", Cut::Slice)],
                }],
            },
            day(vec![fixed(300, 0, false, false)]),
        ];
        let t = run(&phases, &[grams("carrot", 1000.0, prep(300.0, None, 1.0))]);
        assert_eq!(t.eve_active_min, 10);
        assert_eq!(t.active_min, 5);
        assert!(t.express);
    }

    #[test]
    fn temps_saisis() {
        let t = entered(15, 35);
        assert!(t.express);
        assert_eq!(t.source, TimingSource::Entered);
    }
}
