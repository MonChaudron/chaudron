// Menus : dates, portions d'un créneau, copie d'une semaine. Les dates sont des jours ISO (`2026-10-18`).
import { roundQty, type Eater, type PortionLine, type Scaled } from './recipes.ts';
import type { Portions } from './summary.ts';

/** Jour ISO décalé de `n` jours (calcul en UTC : pas d'effet des changements d'heure). */
export function addDays(iso: string, n: number): string {
  const [y, m, d] = iso.split('-').map(Number);
  const date = new Date(Date.UTC(y, m - 1, d + n));
  return date.toISOString().slice(0, 10);
}

/** `n` jours à partir de `start`. */
export function weekDays(start: string, n: number): string[] {
  return Array.from({ length: n }, (_, i) => addDays(start, i));
}

/** Aujourd'hui, à l'heure du téléphone. */
export function todayIso(now = new Date()): string {
  const local = new Date(now.getTime() - now.getTimezoneOffset() * 60_000);
  return local.toISOString().slice(0, 10);
}

const weekdays = ['dimanche', 'lundi', 'mardi', 'mercredi', 'jeudi', 'vendredi', 'samedi'];
const months = ['janvier', 'février', 'mars', 'avril', 'mai', 'juin', 'juillet', 'août', 'septembre', 'octobre', 'novembre', 'décembre'];

/** « mercredi 21 octobre », « dimanche 1er novembre ». */
export function dateText(iso: string): string {
  const [y, m, d] = iso.split('-').map(Number);
  const weekday = weekdays[new Date(Date.UTC(y, m - 1, d)).getUTCDay()];
  return `${weekday} ${d === 1 ? '1er' : d} ${months[m - 1]}`;
}

/** Jour court : « mer. 21 ». */
export function shortDateText(iso: string): string {
  const [y, m, d] = iso.split('-').map(Number);
  const weekday = weekdays[new Date(Date.UTC(y, m - 1, d)).getUTCDay()];
  return `${weekday.slice(0, 3)}. ${d}`;
}

/** « Aujourd’hui », « Demain », « Hier », sinon « Mercredi 21 octobre ». */
export function dayLabel(iso: string, today: string): string {
  if (iso === today) return 'Aujourd’hui';
  if (iso === addDays(today, 1)) return 'Demain';
  if (iso === addDays(today, -1)) return 'Hier';
  const text = dateText(iso);
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** « 4 + 2 = 6 » quand le plat fait aussi les boîtes du lendemain, sinon « 4 ». */
export function servingsText(slot: { diners: number; next_lunch_covers: number; covers_next_lunch: boolean }): string {
  if (!slot.covers_next_lunch || slot.next_lunch_covers === 0) return String(slot.diners);
  return `${slot.diners} + ${slot.next_lunch_covers} = ${slot.diners + slot.next_lunch_covers}`;
}

/** Quantité d'une ligne pour un créneau : la portion standard × le multiplicateur de son rôle. */
export function scaleWith(line: PortionLine, scale: Portions): Scaled {
  if (line.qty == null) return { total: null, perEater: [] };
  if (line.per_batch) return { total: line.qty, perEater: [] };
  return { total: roundQty(line.qty * scale[line.role], line.round), perEater: [] };
}

interface SlotEaters {
  diners_fixed: boolean;
  next_lunch_covers_fixed: boolean;
  eaters: { name: string; at: string; portions: Portions }[];
}

/**
 * Qui mange ce plat, pour le détail par membre : au repas, puis en boîte le lendemain. Vide quand un nombre est
 * fixé (un invité, deux boîtes) : les quantités viennent alors du multiplicateur, pas de chacun.
 */
export function slotEaters(slot: SlotEaters): Eater[] {
  if (slot.diners_fixed || slot.next_lunch_covers_fixed) return [];
  return slot.eaters.map((e) => ({ name: e.at === 'box' ? `${e.name} (boîte)` : e.name, portions: e.portions }));
}

interface CopiedSlot {
  date: string;
  meal: 'lunch' | 'dinner';
  recipe: { slug: string };
  variant: { label: string };
  covers_next_lunch: boolean;
  note?: string | null;
}

/** Créneau à publier (`PUT …/menus/{week_start}`). */
export interface SlotDraft {
  date: string;
  meal: 'lunch' | 'dinner';
  recipe: string;
  variant: string;
  covers_next_lunch: boolean;
  note: string | null;
}

/**
 * Refaire une semaine : les mêmes plats, décalés de `from` à `to`. Les portions repartent de la présence (ni nombre
 * fixé, ni jour d'origine d'un plat déplacé).
 */
export function copySlots(slots: CopiedSlot[], from: string, to: string): SlotDraft[] {
  const days = Math.round((Date.parse(`${to}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86_400_000);
  return slots.map((s) => ({
    date: addDays(s.date, days),
    meal: s.meal,
    recipe: s.recipe.slug,
    variant: s.variant.label,
    covers_next_lunch: s.covers_next_lunch,
    note: s.note ?? null,
  }));
}

/** Premier jour proposé pour un nouveau menu : le lendemain du dernier repas prévu, et pas avant aujourd'hui. */
export function nextMenuStart(menus: { last_date?: string | null }[], today: string): string {
  const last = menus.map((m) => m.last_date).filter((d): d is string => !!d).sort().at(-1);
  if (!last) return today;
  const next = addDays(last, 1);
  return next > today ? next : today;
}

interface MenuSpan {
  week_start: string;
  first_date?: string | null;
  last_date?: string | null;
}

/** Le menu des courses : celui en cours (le plus récent s'ils se chevauchent), sinon le prochain, sinon le dernier. */
export function currentMenu<T extends MenuSpan>(menus: T[], today: string): T | undefined {
  const dated = menus.filter((m) => m.first_date && m.last_date);
  const running = dated.filter((m) => m.first_date! <= today && today <= m.last_date!).sort((a, b) => b.week_start.localeCompare(a.week_start));
  if (running.length) return running[0];
  const next = dated.filter((m) => m.first_date! > today).sort((a, b) => a.first_date!.localeCompare(b.first_date!));
  if (next.length) return next[0];
  return [...menus].sort((a, b) => b.week_start.localeCompare(a.week_start))[0];
}

/** Temps d'un plat, tel que le serveur le donne. */
export interface TimingLike {
  active_min: number;
  total_min: number;
  /** Faux quand une masse manquait : le temps est sous-estimé. */
  complete: boolean;
  /** `computed` : calculé pour les portions ; `entered` : saisi avec la recette. */
  source: 'computed' | 'entered';
}

const upTo5 = (min: number) => Math.max(5, Math.ceil(min / 5) * 5);

/** « 45 min actives · 55 min » : calculé, arrondi aux 5 min du dessus (« ≈ » s'il manquait une masse) ; saisi, tel
 * quel et « (estimé) ». */
export function timingText(t: TimingLike): string {
  if (t.source === 'entered') return `${t.active_min} min actives · ${t.total_min} min (estimé)`;
  const { active, total } = timingMinutes(t);
  const text = `${active} min actives · ${total} min`;
  return t.complete ? text : `≈ ${text}`;
}

/** Les minutes à afficher : calculées, arrondies aux 5 min du dessus ; saisies, telles quelles. */
export function timingMinutes(t: TimingLike): { active: number; total: number } {
  if (t.source === 'entered') return { active: t.active_min, total: t.total_min };
  return { active: upTo5(t.active_min), total: upTo5(t.total_min) };
}

/** L'écart des dernières cuissons d'une recette (`RecipeMeasures.summary`). */
export type MeasureSummaryLike = { count: number; computed_min: number; measured_min: number; notable: boolean };

/** « Chez vous : 62 min, calculé : 45 min » quand l'écart dépasse 25 % ; sinon rien. Le calculé s'arrondit comme
 * ailleurs, le réel se dit à la minute. */
export function measuredText(summary: MeasureSummaryLike | null | undefined): string | null {
  if (!summary?.notable) return null;
  return `Chez vous : ${summary.measured_min} min, calculé : ${upTo5(summary.computed_min)} min`;
}

/** Le rythme de découpe du foyer, tiré de ses cuissons mesurées (calculé à partir de 3). */
export function paceText(pace: number, cookings: number): string {
  if (cookings < 3) return `Pas encore mesuré : il faut 3 cuissons suivies sur l’Echo Show (encore ${3 - cookings}).`;
  const measured = `(${cookings} cuissons mesurées)`;
  const percent = Math.round(Math.abs(pace - 1) * 100);
  if (percent < 5) return `Au rythme du barème ${measured}.`;
  return `Découpe ${percent} % plus ${pace > 1 ? 'lente' : 'rapide'} que le barème ${measured}.`;
}

/** Temps actif maximal de chaque soir, du lundi au dimanche (`null` : sans limite ce soir-là). */
export type Limits = (number | null)[];

const limitText = (min: number | null) => (min == null ? 'sans limite' : `${min} min`);
const same = (days: Limits) => days.every((d) => d === days[0]);
const shortDays = ['lun.', 'mar.', 'mer.', 'jeu.', 'ven.', 'sam.', 'dim.'];

/** « En semaine : 30 min · le week-end : sans limite », « Chaque soir : 30 min », « Pas de limite ». */
export function weekdayLimitText(limits: Limits | null | undefined): string {
  if (!limits || limits.every((d) => d == null)) return 'Pas de limite';
  if (same(limits)) return `Chaque soir : ${limitText(limits[0])}`;
  const week = limits.slice(0, 5);
  const weekend = limits.slice(5);
  if (same(week) && same(weekend)) return `En semaine : ${limitText(week[0])} · le week-end : ${limitText(weekend[0])}`;
  return limits.map((d, i) => `${shortDays[i]} ${d ?? '—'}`).join(' · ');
}

/** Le réglage avec cinq soirs de semaine ou les deux du week-end mis à `value` d'un coup ; sans réglage, les
 * autres jours valent `blank` (le formulaire passe ses textes et ''). */
export function fillLimits<T = number | null>(limits: readonly T[] | null | undefined, days: 'week' | 'weekend', value: T, blank: T = null as T): T[] {
  const base = limits?.length === 7 ? [...limits] : Array<T>(7).fill(blank);
  const [from, to] = days === 'week' ? [0, 5] : [5, 7];
  for (let i = from; i < to; i++) base[i] = value;
  return base;
}
