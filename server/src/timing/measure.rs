//! Le temps réel d'une cuisson, tiré du journal de la cuisson partagée (`cooking_marks`) : chaque marque ouvre un
//! écran (un geste au pas à pas, une phase en mode rapide) qui dure jusqu'à la marque suivante. Ce qui n'est pas
//! mesuré compte pour le calculé : le dernier écran quand la fin n'est pas dite, une pause, le service.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;

use super::{CutLine, PhaseTime, StepTime, compute::Screen};

/// Au-delà du prévu de l'écran, plus de 20 min : une pause, pas un geste lent.
pub const PAUSE_S: f64 = 1200.0;

/// Une avance de la cuisson partagée.
#[derive(Clone, Copy, Debug)]
pub struct Mark {
    pub phase: i16,
    pub step: Option<i16>,
    pub at: OffsetDateTime,
}

/// Une phase de la cuisson : son temps calculé et son temps réel (nul : pas passée, ou faite la veille).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PhaseMeasure {
    pub title: String,
    pub computed_s: i32,
    pub measured_s: Option<i32>,
}

/// Un écran de découpe mesuré, pour caler le barème : ses coupes, le réel et le calculé au barème seul.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrepPart {
    pub cuts: Vec<CutLine>,
    pub measured_s: i32,
    pub computed_s: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    /// Réel moins calculé, sur toute la cuisson.
    pub deviation_s: f64,
    pub phases: Vec<PhaseMeasure>,
    /// Découpe mesurée et calculée au barème seul, sur les écrans de découpe passés sans pause.
    pub prep: Option<(f64, f64)>,
    pub parts: Vec<PrepPart>,
}

type Key = (usize, Option<usize>);

/// Mesure une cuisson. `marks` : dans l'ordre ; `end` : la fin dite (sans elle, le dernier écran compte pour son
/// calculé) ; `phases`, `titles`, `screens` : la variante cuisinée ; `pace` : rythme du foyer ; `with_prep` : la
/// découpe compte pour le rythme (pas si elle a été faite la veille). Nul si une phase du jour n'a pas été passée.
pub fn measure(
    marks: &[Mark],
    end: Option<OffsetDateTime>,
    phases: &[PhaseTime],
    titles: &[String],
    screens: &[Vec<Screen>],
    pace: f64,
    with_prep: bool,
) -> Option<Measure> {
    let indices = |key: Key| -> Vec<usize> {
        let count = screens.get(key.0).map_or(0, Vec::len);
        match key.1 {
            Some(s) if s < count => vec![s],
            Some(_) => Vec::new(),
            None => (0..count).collect(),
        }
    };
    let expected = |key: Key| -> f64 {
        indices(key)
            .into_iter()
            .map(|i| screens[key.0][i].expected_s(pace))
            .sum()
    };
    // Par écran : durée cumulée (un retour en arrière y ajoute) et s'il a une part non mesurée.
    let mut order: Vec<Key> = Vec::new();
    let mut spent: HashMap<Key, (f64, bool)> = HashMap::new();
    for (i, mark) in marks.iter().enumerate() {
        let Ok(phase) = usize::try_from(mark.phase) else {
            continue;
        };
        if phases.get(phase).is_none_or(|p| p.day_offset < 0) {
            continue;
        }
        let key = (phase, mark.step.and_then(|s| usize::try_from(s).ok()));
        if indices(key).is_empty() {
            continue;
        }
        let planned = expected(key);
        let stop = marks.get(i + 1).map(|m| m.at).or(end);
        let (seconds, unmeasured) = match stop {
            Some(stop) => {
                let seconds = (stop - mark.at).as_seconds_f64().max(0.0);
                if seconds > planned + PAUSE_S {
                    (planned, true)
                } else {
                    (seconds, false)
                }
            }
            None => (planned, true),
        };
        let entry = spent.entry(key).or_insert_with(|| {
            order.push(key);
            (0.0, false)
        });
        entry.0 += seconds;
        entry.1 |= unmeasured;
    }
    let visited: HashSet<usize> = order.iter().map(|k| k.0).collect();
    let today = phases.iter().enumerate().filter(|(_, p)| p.day_offset >= 0);
    if today.clone().any(|(i, _)| !visited.contains(&i)) {
        return None;
    }
    let mut deviation = 0.0;
    let mut by_phase: HashMap<usize, f64> = HashMap::new();
    let (mut prep_measured, mut prep_computed) = (0.0, 0.0);
    let mut parts = Vec::new();
    for key in &order {
        let (seconds, unmeasured) = spent[key];
        let gap = seconds - expected(*key);
        deviation += gap;
        *by_phase.entry(key.0).or_default() += gap;
        let list = indices(*key);
        if with_prep && !unmeasured && list.iter().all(|&i| screens[key.0][i].prep) {
            let computed: f64 = list.iter().map(|&i| screens[key.0][i].active_s).sum();
            prep_measured += seconds;
            prep_computed += computed;
            let cuts = list
                .iter()
                .filter_map(|&i| match &phases[key.0].times[i] {
                    StepTime::Prep { cuts } => Some(cuts.clone()),
                    _ => None,
                })
                .flatten()
                .collect();
            parts.push(PrepPart {
                cuts,
                measured_s: seconds.round() as i32,
                computed_s: computed.round() as i32,
            });
        }
    }
    let phases = phases
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let computed: f64 = screens
                .get(i)
                .map_or(0.0, |s| s.iter().map(|s| s.expected_s(pace)).sum());
            PhaseMeasure {
                title: titles.get(i).cloned().unwrap_or_default(),
                computed_s: computed.round() as i32,
                measured_s: (p.day_offset >= 0)
                    .then(|| (computed + by_phase.get(&i).copied().unwrap_or(0.0)).round() as i32),
            }
        })
        .collect();
    Some(Measure {
        deviation_s: deviation,
        phases,
        prep: (prep_computed > 0.0).then_some((prep_measured, prep_computed)),
        parts,
    })
}

/// Médiane (nulle sans valeur).
pub fn median(mut values: Vec<f64>) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::Cut;
    use time::Duration;

    fn t0() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_766_000_000).unwrap()
    }

    fn mark(phase: i16, step: Option<i16>, minutes: i64) -> Mark {
        Mark {
            phase,
            step,
            at: t0() + Duration::minutes(minutes),
        }
    }

    fn prep_time(code: &str) -> StepTime {
        StepTime::Prep {
            cuts: vec![CutLine {
                ingredient: code.into(),
                cut: Cut::Dice,
                shape_g: None,
            }],
        }
    }

    fn fixed() -> StepTime {
        StepTime::Fixed {
            active_s: 0,
            wait_s: 0,
            background: false,
            join: false,
        }
    }

    fn screen(minutes: f64, prep: bool) -> Screen {
        Screen {
            active_s: minutes * 60.0,
            wait_s: 0.0,
            background: false,
            prep,
        }
    }

    /// Découper (carottes 10 min, oignon 5 min), cuire 20 min.
    fn recipe() -> (Vec<PhaseTime>, Vec<String>, Vec<Vec<Screen>>) {
        (
            vec![
                PhaseTime {
                    day_offset: 0,
                    times: vec![prep_time("carrot"), prep_time("onion")],
                },
                PhaseTime {
                    day_offset: 0,
                    times: vec![fixed()],
                },
            ],
            vec!["Découper".into(), "Cuire".into()],
            vec![
                vec![screen(10.0, true), screen(5.0, true)],
                vec![screen(20.0, false)],
            ],
        )
    }

    #[test]
    fn duree_par_phase() {
        let (phases, titles, screens) = recipe();
        let marks = [mark(0, Some(0), 0), mark(0, Some(1), 14), mark(1, None, 21)];
        let end = t0() + Duration::minutes(46);
        let m = measure(&marks, Some(end), &phases, &titles, &screens, 1.0, true).unwrap();
        assert_eq!(m.phases[0].measured_s, Some(21 * 60));
        assert_eq!(m.phases[0].computed_s, 15 * 60);
        assert_eq!(m.phases[1].measured_s, Some(25 * 60));
        assert_eq!(m.deviation_s, 11.0 * 60.0);
        assert_eq!(m.prep, Some((21.0 * 60.0, 15.0 * 60.0)));
        assert_eq!(m.parts.len(), 2);
        assert_eq!(m.parts[0].measured_s, 14 * 60);
    }

    #[test]
    fn pause_ignoree() {
        let (phases, titles, screens) = recipe();
        // Deux heures sur l'oignon : une pause ; il compte pour ses 5 min et sort de la découpe mesurée.
        let marks = [
            mark(0, Some(0), 0),
            mark(0, Some(1), 12),
            mark(1, None, 132),
        ];
        let end = t0() + Duration::minutes(152);
        let m = measure(&marks, Some(end), &phases, &titles, &screens, 1.0, true).unwrap();
        assert_eq!(m.phases[0].measured_s, Some(17 * 60));
        assert_eq!(m.deviation_s, 2.0 * 60.0);
        assert_eq!(m.prep, Some((12.0 * 60.0, 10.0 * 60.0)));
    }

    #[test]
    fn dernier_ecran_au_calcule_sans_fin() {
        let (phases, titles, screens) = recipe();
        let marks = [mark(0, None, 0), mark(1, None, 30)];
        let m = measure(&marks, None, &phases, &titles, &screens, 1.0, true).unwrap();
        assert_eq!(m.phases[1].measured_s, Some(20 * 60));
        assert_eq!(m.deviation_s, 15.0 * 60.0);
        assert_eq!(
            m.prep,
            Some((30.0 * 60.0, 15.0 * 60.0)),
            "mode rapide : la phase entière"
        );
    }

    #[test]
    fn phase_sautee_pas_de_mesure() {
        let (phases, titles, screens) = recipe();
        let marks = [mark(1, None, 0)];
        assert_eq!(
            measure(&marks, None, &phases, &titles, &screens, 1.0, true),
            None
        );
    }

    #[test]
    fn rythme_du_foyer_dans_le_prevu() {
        let (phases, titles, screens) = recipe();
        // Rythme 2 : la découpe prévue fait 30 min ; 50 min n'est pas une pause.
        let marks = [mark(0, None, 0), mark(1, None, 50)];
        let m = measure(&marks, None, &phases, &titles, &screens, 2.0, true).unwrap();
        assert_eq!(m.prep, Some((50.0 * 60.0, 15.0 * 60.0)));
        assert_eq!(m.deviation_s, 20.0 * 60.0);
    }

    #[test]
    fn decoupe_de_la_veille_hors_du_rythme() {
        let (phases, titles, screens) = recipe();
        let marks = [mark(0, None, 0), mark(1, None, 30)];
        let m = measure(&marks, None, &phases, &titles, &screens, 1.0, false).unwrap();
        assert_eq!(m.prep, None);
        assert!(m.parts.is_empty());
    }

    #[test]
    fn mediane() {
        assert_eq!(median(vec![]), None);
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), Some(2.5));
    }
}
