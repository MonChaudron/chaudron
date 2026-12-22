//! Les textes d'une recette rendus pour une tablée : le contexte des gabarits vient des lignes servies (barème,
//! arrondi, remplacement choisi sur la liste), sous le code de la ligne de la recette.

use std::collections::HashMap;

use serde::Serialize;
use utoipa::ToSchema;

use super::render::{self, Ctx, How, LineView};
use crate::{cooking::CookingLine, recipes::Recipe, types::Unit, units};

/// Un écran rendu pour une tablée : les quantités à la place des gabarits.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct Rendered {
    pub text: String,
    /// Ce qu'Alexa lit, nombres en mots : le texte lu rendu, ou le texte rendu pour la voix quand il a des gabarits ;
    /// nul sinon (Alexa lit `text`).
    pub spoken_text: Option<String>,
}

/// Contexte des gabarits : `served` est dans l'ordre des lignes de la recette, et `codes` leurs codes.
pub fn ctx<'a>(codes: &'a [String], recipe: &Recipe, served: &[CookingLine]) -> Ctx<'a> {
    let lines: HashMap<&str, LineView> = codes
        .iter()
        .zip(recipe.ingredients.iter().zip(served))
        .map(|(code, (line, s))| {
            let pieces = match s.unit {
                Unit::Piece => s.qty,
                unit => line.piece_g.and_then(|g| {
                    let grams = units::grams(s.qty?, unit, None, None)?;
                    Some((grams / f64::from(g)) as f32)
                }),
            };
            let view = LineView {
                qty: s.qty,
                unit: s.unit,
                name: s.name.clone(),
                pieces,
            };
            (code.as_str(), view)
        })
        .collect();
    Ctx {
        lines,
        ..Ctx::default()
    }
}

/// Un écran rendu : le texte, et pour la voix le texte lu s'il y en a un, sinon le texte quand il a des gabarits.
pub fn rendered(text: &str, spoken_text: Option<&str>, ctx: &Ctx) -> Rendered {
    let screen = render::render(text, ctx, How::Screen);
    let spoken_text = match spoken_text {
        Some(spoken) => Some(render::render(spoken, ctx, How::Voice)),
        None => Some(render::render(text, ctx, How::Voice)).filter(|voice| *voice != screen),
    };
    Rendered {
        text: screen,
        spoken_text,
    }
}

/// Remplit `rendered` sur chaque phase et chaque geste de la recette, pour les lignes servies.
pub fn render_recipe(recipe: &mut Recipe, served: &[CookingLine]) {
    let codes: Vec<String> = recipe
        .ingredients
        .iter()
        .map(|l| l.ingredient.clone())
        .collect();
    let ctx = ctx(&codes, recipe, served);
    for variant in &mut recipe.variants {
        for phase in &mut variant.phases {
            phase.rendered = Some(rendered(&phase.text, phase.spoken_text.as_deref(), &ctx));
            for step in &mut phase.steps {
                step.rendered = Some(rendered(&step.text, step.spoken_text.as_deref(), &ctx));
            }
        }
    }
}

/// Écrans de la recette qui écrivent une quantité en dur (texte ou texte lu) : à reprendre en gabarits.
pub fn unrendered(recipe: &Recipe) -> i32 {
    let fixed = |text: &str, spoken: Option<&str>| {
        render::has_fixed_quantity(text) || spoken.is_some_and(render::has_fixed_quantity)
    };
    let count = recipe
        .variants
        .iter()
        .flat_map(|v| &v.phases)
        .map(|p| {
            usize::from(fixed(&p.text, p.spoken_text.as_deref()))
                + p.steps
                    .iter()
                    .filter(|s| fixed(&s.text, s.spoken_text.as_deref()))
                    .count()
        })
        .sum::<usize>();
    i32::try_from(count).unwrap_or(i32::MAX)
}
