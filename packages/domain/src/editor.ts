// Éditeur de recettes : slug tiré du titre, recette lue → corps du PUT.
import type { Round, Unit } from './recipes.ts';
import type { Portions } from './summary.ts';
import { searchKey } from './summary.ts';

/** Slug valide pour le serveur : minuscules, chiffres, tirets simples, 80 caractères au plus. */
export function slugify(title: string): string {
  return searchKey(title)
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 80)
    .replace(/-+$/, '');
}

type State = 'fresh' | 'frozen' | 'canned' | 'dried' | 'cooked';

export interface StepData {
  key?: string | null;
  text: string;
  spoken_text?: string | null;
  timer_s?: number | null;
  video_url?: string | null;
  equipment?: string | null;
  params?: unknown;
  /** Données de temps du geste (design-temps.md), gardées telles quelles. */
  time?: unknown;
}

export interface PhaseData {
  key?: string | null;
  title: string;
  text: string;
  spoken_text?: string | null;
  timer_s?: number | null;
  day_offset: number;
  /** Données de temps d'une phase sans gestes. */
  time?: unknown;
  steps: readonly StepData[];
}

export interface VariantData {
  key?: string | null;
  label: string;
  equipment: readonly string[];
  active_min: number;
  total_min: number;
  vessels: number;
  is_default: boolean;
  phases: readonly PhaseData[];
}

export interface LineData {
  key?: string | null;
  ingredient: string;
  state: State;
  qty?: number | null;
  unit: Unit;
  role: keyof Portions;
  optional: boolean;
  per_batch: boolean;
  /** Arrondi de cuisine (lignes en pièces) : à la pièce ou au demi. */
  round?: Round | null;
  note?: string | null;
}

/** Recette telle que l'API la renvoie (les champs utiles à l'éditeur). */
export interface RecipeData {
  slug: string;
  title: string;
  description: string;
  tags: readonly string[];
  season_months: readonly number[];
  source?: string | null;
  ingredients: readonly LineData[];
  variants: readonly VariantData[];
}

/** La clé stable d'un élément, quand il en a une (le serveur garde la place des notes et des propositions). */
const keyOf = (item: { key?: string | null }) => (item.key ? { key: item.key } : {});

/**
 * Les données de temps d'une variante sont complètes : chaque geste, ou chaque phase sans gestes, en a. Le serveur
 * refuse une variante à moitié chiffrée ; un geste ajouté dans l'éditeur n'en a pas.
 */
export function timesComplete(variant: TimedVariant): boolean {
  return variant.phases.every((p) => (p.steps?.length ? p.steps.every((s) => s.time != null) : p.time != null));
}

/** Ce qu'il faut d'une variante (lue ou en cours d'édition) pour juger de ses données de temps. */
type TimedVariant = { phases: readonly { time?: unknown; steps?: readonly { time?: unknown }[] }[] };

/** La variante a des données de temps, mais pas partout (un geste ajouté) : à l'enregistrement, elle les perd et
 * revient à ses temps saisis. L'éditeur le dit avant. */
export function timesDropped(variant: TimedVariant): boolean {
  const any = variant.phases.some((p) => p.time != null || (p.steps ?? []).some((s) => s.time != null));
  return any && !timesComplete(variant);
}

/** `time` quand il y en a un et que la variante les garde ; sinon la variante garde ses temps saisis. */
const timeOf = (item: { time?: unknown }, keep: boolean) => (keep && item.time != null ? { time: item.time } : {});

/** Corps du PUT pour republier une recette lue, sans les champs calculés par le serveur ; les clés sont gardées. */
export function recipeToInput(recipe: RecipeData) {
  return {
    slug: recipe.slug,
    title: recipe.title,
    description: recipe.description,
    tags: [...recipe.tags],
    season_months: [...recipe.season_months],
    source: recipe.source ?? null,
    ingredients: recipe.ingredients.map((l) => ({
      ...keyOf(l),
      ingredient: l.ingredient,
      state: l.state,
      qty: l.qty ?? null,
      unit: l.unit,
      role: l.role,
      optional: l.optional,
      per_batch: l.per_batch,
      ...(l.round ? { round: l.round } : {}),
      note: l.note ?? null,
    })),
    variants: recipe.variants.map((v) => {
      const keep = timesComplete(v);
      return {
        ...keyOf(v),
        label: v.label,
        equipment: [...v.equipment],
        active_min: v.active_min,
        total_min: v.total_min,
        vessels: v.vessels,
        is_default: v.is_default,
        phases: v.phases.map((p) => ({
          ...keyOf(p),
          title: p.title,
          text: p.text,
          spoken_text: p.spoken_text ?? null,
          timer_s: p.timer_s ?? null,
          day_offset: p.day_offset,
          ...timeOf(p, keep),
          steps: p.steps.map((s) => ({
            ...keyOf(s),
            text: s.text,
            spoken_text: s.spoken_text ?? null,
            timer_s: s.timer_s ?? null,
            video_url: s.video_url ?? null,
            equipment: s.equipment ?? null,
            params: s.params ?? {},
            ...timeOf(s, keep),
          })),
        })),
      };
    }),
  };
}

/** Nom et forme d'achat proposés pour un ingrédient créé depuis une ligne Ciqual (« Petits pois, surgelés, crus »). */
export function fromFood(foodName: string): { name: string; state: State } {
  const name = foodName.split(',')[0].trim();
  const key = searchKey(foodName);
  const state: State = /surgel/.test(key)
    ? 'frozen'
    : /appertis|en conserve|semi-conserve/.test(key)
      ? 'canned'
      : /deshydrat|\bseche?s?\b/.test(key)
        ? 'dried'
        : /, (cuit|cuite|cuits|cuites)\b|bouilli/.test(key)
          ? 'cooked'
          : 'fresh';
  return { name, state };
}

/** Rôle proposé pour une ligne, d'après le rayon de l'ingrédient. */
export function roleForAisle(aisle: string): keyof Portions {
  if (aisle === 'butcher' || aisle === 'fish') return 'protein';
  if (aisle === 'produce' || aisle === 'frozen') return 'veg';
  return 'other';
}
