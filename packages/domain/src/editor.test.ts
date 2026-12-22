import assert from 'node:assert/strict';
import { test } from 'node:test';

import { fromFood, recipeToInput, roleForAisle, slugify, timesDropped } from './editor.ts';

test('slug tiré du titre', () => {
  assert.equal(slugify('Chili con carne'), 'chili-con-carne');
  assert.equal(slugify('  Bœuf bourguignon à l’ancienne ! '), 'boeuf-bourguignon-a-l-ancienne');
  assert.equal(slugify('Pâtes -- au thon'), 'pates-au-thon');
  assert.equal(slugify('!!!'), '');
  assert.equal(slugify('a'.repeat(100)).length, 80);
  assert.ok(!slugify(`${'a'.repeat(79)} b`).endsWith('-'));
});

test('une recette lue redevient le corps du PUT', () => {
  const recipe = {
    slug: 'chili',
    title: 'Chili',
    description: '',
    tags: ['batch'],
    season_months: [10],
    source: null,
    updated_at: '2026-10-16T10:00:00Z',
    ingredients: [
      { ingredient: 'minced_beef', ingredient_id: 'x', name: 'Bœuf haché', state: 'fresh', qty: 150, unit: 'g', role: 'protein', optional: false, per_batch: false, note: null },
      { ingredient: 'coriander', ingredient_id: 'y', name: 'Coriandre', state: 'fresh', qty: null, unit: 'g', role: 'other', optional: true, per_batch: false, note: 'au goût' },
      { ingredient: 'garlic', ingredient_id: 'z', name: 'Ail', state: 'fresh', qty: 0.4, unit: 'piece', role: 'other', optional: false, per_batch: false, round: 'piece', note: null },
    ],
    variants: [
      {
        id: 'v1', label: 'Cookeo', equipment: ['cookeo_6l'], missing_equipment: ['cookeo_6l'], active_min: 15, total_min: 35, vessels: 1, is_default: true,
        phases: [{ title: 'Dorer', text: 'Dorer.', spoken_text: null, timer_s: 300, day_offset: 0,
          steps: [{ text: 'Émincer.', spoken_text: null, timer_s: null, video_url: null, equipment: null, params: {} }] }],
      },
    ],
  } as const;
  assert.deepEqual(recipeToInput(recipe), {
    slug: 'chili',
    title: 'Chili',
    description: '',
    tags: ['batch'],
    season_months: [10],
    source: null,
    ingredients: [
      { ingredient: 'minced_beef', state: 'fresh', qty: 150, unit: 'g', role: 'protein', optional: false, per_batch: false, note: null },
      { ingredient: 'coriander', state: 'fresh', qty: null, unit: 'g', role: 'other', optional: true, per_batch: false, note: 'au goût' },
      { ingredient: 'garlic', state: 'fresh', qty: 0.4, unit: 'piece', role: 'other', optional: false, per_batch: false, round: 'piece', note: null },
    ],
    variants: [
      {
        label: 'Cookeo', equipment: ['cookeo_6l'], active_min: 15, total_min: 35, vessels: 1, is_default: true,
        phases: [{ title: 'Dorer', text: 'Dorer.', spoken_text: null, timer_s: 300, day_offset: 0,
          steps: [{ text: 'Émincer.', spoken_text: null, timer_s: null, video_url: null, equipment: null, params: {} }] }],
      },
    ],
  });
});

test('ingrédient proposé depuis une ligne Ciqual', () => {
  assert.deepEqual(fromFood('Petits pois, surgelés, crus'), { name: 'Petits pois', state: 'frozen' });
  assert.deepEqual(fromFood('Carotte, appertisée, égouttée'), { name: 'Carotte', state: 'canned' });
  assert.deepEqual(fromFood('Lentille corail, sèche'), { name: 'Lentille corail', state: 'dried' });
  assert.deepEqual(fromFood('Crevette, cuite'), { name: 'Crevette', state: 'cooked' });
  assert.deepEqual(fromFood('Navet, pelé, cru'), { name: 'Navet', state: 'fresh' });
  assert.deepEqual(fromFood('Boeuf braisé'), { name: 'Boeuf braisé', state: 'fresh' });
});

test('rôle par défaut selon le rayon', () => {
  assert.equal(roleForAisle('butcher'), 'protein');
  assert.equal(roleForAisle('fish'), 'protein');
  assert.equal(roleForAisle('produce'), 'veg');
  assert.equal(roleForAisle('grocery'), 'other');
});

const timedRecipe = (extraStep: boolean) => ({
  slug: 'wok',
  title: 'Wok',
  description: '',
  tags: [],
  season_months: [],
  source: null,
  ingredients: [
    { ingredient: 'pork', state: 'fresh', qty: 150, unit: 'g', role: 'protein', optional: false, per_batch: false, note: null },
  ],
  variants: [
    {
      label: 'Wok', equipment: ['hob'], active_min: 15, total_min: 20, vessels: 1, is_default: true,
      phases: [
        { title: 'Découper', text: 'Porc en lamelles.', spoken_text: null, timer_s: null, day_offset: 0, time: null,
          steps: [
            { text: 'Lamelles.', spoken_text: null, timer_s: null, video_url: null, equipment: null, params: {},
              time: { kind: 'prep', cuts: [{ ingredient: 'pork', cut: 'fine' }] } },
            ...(extraStep
              ? [{ text: 'Ajouté dans l’éditeur.', spoken_text: null, timer_s: null, video_url: null, equipment: null, params: {}, time: null }]
              : []),
          ] },
        { title: 'Wok', text: 'Saisir.', spoken_text: null, timer_s: null, day_offset: 0,
          time: { kind: 'batch', vessel: 'wok', use: 'sear', ingredients: ['pork'], active_s: 150 }, steps: [] },
      ],
    },
  ],
} as const);

test('les données de temps restent dans le corps du PUT', () => {
  const input = recipeToInput(timedRecipe(false));
  const [cut, wok] = input.variants[0].phases;
  assert.deepEqual(cut.steps[0].time, { kind: 'prep', cuts: [{ ingredient: 'pork', cut: 'fine' }] });
  assert.equal('time' in cut, false);
  assert.deepEqual(wok.time, { kind: 'batch', vessel: 'wok', use: 'sear', ingredients: ['pork'], active_s: 150 });
});

test('un geste ajouté sans temps retire les temps de la variante, sans bloquer l’enregistrement', () => {
  const input = recipeToInput(timedRecipe(true));
  for (const phase of input.variants[0].phases) {
    assert.equal('time' in phase, false);
    for (const step of phase.steps) assert.equal('time' in step, false);
  }
});

test('l’éditeur prévient quand une variante va perdre ses temps', () => {
  assert.equal(timesDropped(timedRecipe(false).variants[0]), false);
  assert.equal(timesDropped(timedRecipe(true).variants[0]), true);
  const untimed = { phases: [{ title: 'Dorer', text: 'Dorer.', day_offset: 0, time: null, steps: [{ text: 'Émincer.', time: null }] }] };
  assert.equal(timesDropped(untimed), false, 'sans aucun temps : rien à perdre');
});
