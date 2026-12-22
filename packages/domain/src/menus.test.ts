import assert from 'node:assert/strict';
import { test } from 'node:test';

import { addDays, copySlots, currentMenu, dayLabel, fillLimits, measuredText, nextMenuStart, paceText, scaleWith, servingsText, slotEaters, timingMinutes, timingText, weekDays, weekdayLimitText } from './menus.ts';

test('dates : jours suivants, au-delà du mois et de l’année', () => {
  assert.equal(addDays('2026-10-18', 1), '2026-10-19');
  assert.equal(addDays('2026-10-31', 1), '2026-11-01');
  assert.equal(addDays('2026-12-30', 3), '2027-01-02');
  assert.equal(addDays('2026-03-29', 1), '2026-03-30'); // passage à l'heure d'été
  assert.equal(addDays('2026-10-19', -1), '2026-10-18');
  assert.deepEqual(weekDays('2026-10-18', 3), ['2026-10-18', '2026-10-19', '2026-10-20']);
});

test('nom du jour, relatif à aujourd’hui', () => {
  assert.equal(dayLabel('2026-10-18', '2026-10-18'), 'Aujourd’hui');
  assert.equal(dayLabel('2026-10-19', '2026-10-18'), 'Demain');
  assert.equal(dayLabel('2026-10-17', '2026-10-18'), 'Hier');
  assert.equal(dayLabel('2026-10-21', '2026-10-18'), 'Mercredi 21 octobre');
  assert.equal(dayLabel('2026-11-01', '2026-10-18'), 'Dimanche 1er novembre');
});

test('portions d’un créneau : « 4 + 2 = 6 »', () => {
  assert.equal(servingsText({ diners: 4, next_lunch_covers: 2, covers_next_lunch: true }), '4 + 2 = 6');
  assert.equal(servingsText({ diners: 4, next_lunch_covers: 0, covers_next_lunch: true }), '4');
  assert.equal(servingsText({ diners: 3, next_lunch_covers: 0, covers_next_lunch: false }), '3');
});

const adult = { protein: 1, starch: 1, veg: 1, fat: 1, other: 1 };
const teen = { protein: 1, starch: 2, veg: 1, fat: 1, other: 1 };

test('quantités d’un créneau, d’après son multiplicateur par rôle', () => {
  const scale = { protein: 6, starch: 8, veg: 6, fat: 6, other: 6 };
  assert.equal(scaleWith({ qty: 50, unit: 'g', role: 'starch', per_batch: false }, scale).total, 400);
  // Une ligne par plat ne suit pas les portions ; « au goût » reste sans quantité.
  assert.equal(scaleWith({ qty: 1, unit: 'piece', role: 'other', per_batch: true }, scale).total, 1);
  assert.equal(scaleWith({ qty: null, unit: 'g', role: 'other', per_batch: false }, scale).total, null);
  // L'arrondi de cuisine, comme le serveur : 0,4 × 6 = 2,4 gousses, trois ; 0,25 × 6 = 1,5 poivron.
  assert.equal(scaleWith({ qty: 0.4, unit: 'piece', role: 'other', per_batch: false, round: 'piece' }, scale).total, 3);
  assert.equal(scaleWith({ qty: 0.3, unit: 'piece', role: 'veg', per_batch: false, round: 'half' }, scale).total, 2);
});

test('mangeurs d’un créneau : au repas et en boîte ; aucun si un nombre est fixé', () => {
  const slot = {
    diners_fixed: false,
    next_lunch_covers_fixed: false,
    eaters: [
      { member_id: 'a', name: 'Alice', at: 'meal', portions: adult },
      { member_id: 'l', name: 'Léo', at: 'meal', portions: teen },
      { member_id: 'a', name: 'Alice', at: 'box', portions: adult },
    ],
  };
  assert.deepEqual(
    slotEaters(slot).map((e) => e.name),
    ['Alice', 'Léo', 'Alice (boîte)'],
  );
  assert.deepEqual(slotEaters({ ...slot, diners_fixed: true }), []);
});

test('refaire une semaine : mêmes plats, décalés, portions de nouveau calculées', () => {
  const slots = [
    {
      date: '2026-10-11',
      meal: 'dinner' as const,
      recipe: { slug: 'hachis' },
      variant: { label: 'Four' },
      covers_next_lunch: true,
      diners: 4,
      diners_fixed: false,
      next_lunch_covers: 3,
      next_lunch_covers_fixed: true,
      portions_date: '2026-10-10',
      note: 'riz à part',
    },
    {
      date: '2026-10-13',
      meal: 'dinner' as const,
      recipe: { slug: 'potee' },
      variant: { label: 'Cookeo' },
      covers_next_lunch: false,
      diners: 4,
      diners_fixed: false,
      next_lunch_covers: 0,
      next_lunch_covers_fixed: false,
      portions_date: null,
      note: null,
    },
  ];
  assert.deepEqual(copySlots(slots, '2026-10-11', '2026-10-25'), [
    { date: '2026-10-25', meal: 'dinner', recipe: 'hachis', variant: 'Four', covers_next_lunch: true, note: 'riz à part' },
    { date: '2026-10-27', meal: 'dinner', recipe: 'potee', variant: 'Cookeo', covers_next_lunch: false, note: null },
  ]);
});

test('début du prochain menu : le lendemain du dernier repas prévu, pas avant aujourd’hui', () => {
  assert.equal(nextMenuStart([], '2026-10-17'), '2026-10-17');
  assert.equal(nextMenuStart([{ last_date: '2026-10-23' }, { last_date: '2026-10-16' }], '2026-10-17'), '2026-10-24');
  assert.equal(nextMenuStart([{ last_date: '2026-10-01' }, { last_date: null }], '2026-10-17'), '2026-10-17');
});

test('menu des courses : en cours, sinon le prochain, sinon le dernier', () => {
  const menus = [
    { week_start: '2026-10-11', first_date: '2026-10-11', last_date: '2026-10-17' },
    { week_start: '2026-10-17', first_date: '2026-10-17', last_date: '2026-10-23' },
    { week_start: '2026-10-25', first_date: '2026-10-25', last_date: '2026-10-30' },
  ];
  assert.equal(currentMenu(menus, '2026-10-17')?.week_start, '2026-10-17');
  assert.equal(currentMenu(menus, '2026-10-24')?.week_start, '2026-10-25');
  assert.equal(currentMenu(menus, '2026-11-15')?.week_start, '2026-10-25');
  assert.equal(currentMenu([], '2026-10-17'), undefined);
});

test('temps d’un plat : calculé arrondi à 5 min, saisi tel quel', () => {
  const computed = { active_min: 43, total_min: 51, complete: true, source: 'computed' as const };
  assert.equal(timingText(computed), '45 min actives · 55 min');
  assert.equal(timingText({ ...computed, active_min: 45, total_min: 45 }), '45 min actives · 45 min');
  assert.equal(timingText({ ...computed, complete: false }), '≈ 45 min actives · 55 min');
  assert.equal(timingText({ active_min: 15, total_min: 22, complete: true, source: 'entered' }), '15 min actives · 22 min (estimé)');
  assert.equal(timingText({ ...computed, active_min: 0, total_min: 2 }), '5 min actives · 5 min');
  assert.deepEqual(timingMinutes(computed), { active: 45, total: 55 });
  assert.deepEqual(timingMinutes({ ...computed, source: 'entered' }), { active: 43, total: 51 });
});

test('temps du soir : résumé du réglage', () => {
  assert.equal(weekdayLimitText(null), 'Pas de limite');
  assert.equal(weekdayLimitText([30, 30, 30, 30, 30, 30, 30]), 'Chaque soir : 30 min');
  assert.equal(weekdayLimitText([30, 30, 30, 30, 30, null, null]), 'En semaine : 30 min · le week-end : sans limite');
  assert.equal(weekdayLimitText([null, null, null, null, null, null, null]), 'Pas de limite');
  assert.equal(weekdayLimitText([20, 30, 30, 30, 30, 60, 60]), 'lun. 20 · mar. 30 · mer. 30 · jeu. 30 · ven. 30 · sam. 60 · dim. 60');
});

test('temps du soir : en semaine, le week-end', () => {
  const none = [null, null, null, null, null, null, null];
  assert.deepEqual(fillLimits(none, 'week', 30), [30, 30, 30, 30, 30, null, null]);
  assert.deepEqual(fillLimits([30, 30, 30, 30, 30, null, null], 'weekend', 60), [30, 30, 30, 30, 30, 60, 60]);
  assert.deepEqual(fillLimits(null, 'weekend', null), none);
  assert.deepEqual(fillLimits(['', '', '', '', '', '', ''], 'weekend', '45'), ['', '', '', '', '', '45', '45']);
  assert.deepEqual(fillLimits(null, 'week', '30', ''), ['30', '30', '30', '30', '30', '', '']);
});

test('temps réel : l’écart ne se dit qu’au-delà de 25 %', () => {
  assert.equal(measuredText(null), null);
  assert.equal(measuredText({ count: 2, computed_min: 43, measured_min: 50, notable: false }), null);
  assert.equal(measuredText({ count: 3, computed_min: 43, measured_min: 62, notable: true }), 'Chez vous : 62 min, calculé : 45 min');
  assert.equal(measuredText({ count: 1, computed_min: 43, measured_min: 30, notable: true }), 'Chez vous : 30 min, calculé : 45 min');
});

test('rythme du foyer : pas avant trois cuissons, puis en pourcentage du barème', () => {
  assert.equal(paceText(1, 0), 'Pas encore mesuré : il faut 3 cuissons suivies sur l’Echo Show (encore 3).');
  assert.equal(paceText(1, 2), 'Pas encore mesuré : il faut 3 cuissons suivies sur l’Echo Show (encore 1).');
  assert.equal(paceText(1.02, 4), 'Au rythme du barème (4 cuissons mesurées).');
  assert.equal(paceText(1.2, 5), 'Découpe 20 % plus lente que le barème (5 cuissons mesurées).');
  assert.equal(paceText(0.75, 3), 'Découpe 25 % plus rapide que le barème (3 cuissons mesurées).');
});
