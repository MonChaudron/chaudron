import type { Feedback, Member, MenuSlot, Recipe, RecipeLine, Variant, Warning } from '@chaudron/api';
import {
  dayLabel,
  type Eater,
  equipment as equipmentLabels,
  formatDuration,
  formatQuantity,
  ingredientStates,
  label,
  scaleLine,
  scaleWith,
  seasonText,
  servingsLabel,
  slotEaters,
  space,
  splitTitle,
  timingMinutes,
  measuredText,
  portionsText,
  timingText,
  todayIso,
  unrenderedText,
  variantDelta,
  vignetteOf,
} from '@chaudron/domain';
import { Redirect, Stack as Router, useLocalSearchParams } from 'expo-router';
import { useState } from 'react';
import { Pressable, Text, View } from 'react-native';

import { api } from '../../lib/api';
import { useSession } from '../../lib/session';
import { useTheme } from '../../lib/theme';
import { useCached } from '../../lib/useCached';
import { useLoad } from '../../lib/useLoad';
import { Back, Body, Button, Card, Clamped, Columns, ErrorText, LinkButton, Loading, Pill, Row, Screen, Stack, Tag, Title, useWide, Vignette } from '../../ui';
import { mealLabels, SlotBadges, Warnings, warningsOf } from '../../ui/menu';
import { CommunityCard } from '../../ui/community';
import { Discussion, ProposalForm } from '../../ui/discussion';
import { NutritionSummary } from '../../ui/nutrition';
import { FamilyCard } from '../../ui/similar';
import { RecipeSubstitutions } from '../../ui/substitutions';
import { changeText, NoteForm, Notes, RateMeal } from '../../ui/notes';

export default function RecipeScreen() {
  const { slug, slot, menu } = useLocalSearchParams<{ slug: string; slot?: string; menu?: string }>();
  const { me } = useSession();
  const home = me?.households[0];
  if (me === null) return <Redirect href="/connexion" />;
  if (!home || !slug) {
    return (
      <Screen>
        <Loading />
      </Screen>
    );
  }
  return <RecipeView householdId={home.id} slug={slug} slotId={slot} weekStart={menu} />;
}

/** Ouverte depuis un créneau (`?slot=…&menu=…`) : la variante prévue, les quantités et les avertissements du créneau. */
function RecipeView({ householdId, slug, slotId, weekStart }: { householdId: string; slug: string; slotId?: string; weekStart?: string }) {
  const wide = useWide();
  const { me } = useSession();
  // Les textes sont rendus par le serveur : pour les portions choisies, sinon le créneau ouvert, sinon le foyer au dîner.
  const [servings, setServings] = useState<number | null>(null);
  const planned = useCached(`menu:${householdId}:${weekStart ?? ''}`, async () =>
    slotId && weekStart
      ? api.GET('/api/v1/households/{id}/menus/{week_start}', { params: { path: { id: householdId, week_start: weekStart } } })
      : { data: null },
  );
  const slot = planned.data?.slots.find((s) => s.id === slotId) ?? null;
  const query = servings != null ? { servings } : slot ? { date: slot.date, meal: slot.meal } : {};
  const recipe = useCached(`recipe:${householdId}:${slug}:${JSON.stringify(query)}`, () =>
    api.GET('/api/v1/households/{id}/recipes/{slug}', { params: { path: { id: householdId, slug }, query } }),
  );
  // Pendant qu'un autre rendu se charge, la recette reste affichée.
  const [last, setLast] = useState<Recipe | undefined>(undefined);
  if (recipe.data && recipe.data !== last) setLast(recipe.data);
  // Les apports de ta portion : rien à montrer si la requête échoue.
  const nutrition = useLoad(() => api.GET('/api/v1/households/{id}/recipes/{slug}/nutrition', { params: { path: { id: householdId, slug } } }), [householdId, slug]);
  // Le temps réel des dernières cuissons : rien à montrer si la requête échoue.
  const measured = useLoad(() => api.GET('/api/v1/households/{id}/recipes/{slug}/measured', { params: { path: { id: householdId, slug } } }), [householdId, slug]);
  const members = useCached(`members:${householdId}`, () => api.GET('/api/v1/households/{id}/members', { params: { path: { id: householdId } } }));
  const [chosen, setChosen] = useState<string | null>(null);
  const slotWarnings = slot && planned.data ? warningsOf(planned.data.warnings, slot.id) : [];
  const gapText = measuredText(measured.data?.summary);
  const back = slotId ? <Back href="/" label="Cette semaine" /> : <Back href="/recettes" label="Recettes" />;

  const data = recipe.data ?? (last?.slug === slug ? last : undefined);
  if (!data) {
    return (
      <Screen>
        {back}
        {recipe.error ? <ErrorText>{recipe.error}</ErrorText> : <Loading />}
      </Screen>
    );
  }
  const base = data.variants[0];
  // Sans choix, la première variante que le foyer peut faire avec son matériel.
  const doable = data.variants.find((v) => v.missing_equipment.length === 0) ?? base;
  const variant = data.variants.find((v) => v.id === chosen) ?? data.variants.find((v) => v.label === slot?.variant.label) ?? doable;
  const look = vignetteOf(data.slug, variant.equipment);
  const name = splitTitle(data.title);

  return (
    <Screen>
      <Router.Screen options={{ title: `${data.title} · Chaudron` }} />
      <Row style={{ justifyContent: 'space-between' }}>
        {back}
        <Row gap={space[1]}>
          <LinkButton kind="quiet" label="Historique" href={`/recettes/historique?slug=${data.slug}`} />
          {/* Une recette de la communauté se modifie par l'admin de l'instance ; les autres, par des propositions. */}
          {!data.community || me?.instance_admin ? <LinkButton kind="quiet" label="Modifier" href={`/recettes/modifier?slug=${data.slug}`} /> : null}
        </Row>
      </Row>
      <Vignette hue={look.hue} pictogram={look.pictogram} height={wide ? 180 : 128} />
      <Stack gap={space[3]}>
        <Stack gap={space[1]}>
          <Title>{name.main}</Title>
          {name.rest ? <Body tone="muted" size={wide ? 20 : 18}>{name.rest}</Body> : null}
        </Stack>
        {data.description ? <Clamped text={data.description} /> : null}
        <Meta recipe={data} />
        {gapText ? <Body tone="muted" size={16}>{gapText}</Body> : null}
        {nutrition.data ? <NutritionSummary nutrition={nutrition.data} /> : null}
      </Stack>
      {slot ? <Planned slot={slot} warnings={slotWarnings} /> : null}
      {slot && slot.date <= todayIso() ? (
        <Card>
          <Title level={2}>Comment c’était ?</Title>
          <RateMeal
            householdId={householdId}
            slug={data.slug}
            date={slot.date}
            meal={slot.meal}
            current={slot.rating}
            onDone={() => {
              void planned.reload();
              void recipe.reload();
            }}
          />
        </Card>
      ) : null}

      <Variants recipe={data} variant={variant} base={base} onChoose={setChosen} />
      <FamilyCard householdId={householdId} recipe={data} editable={!data.community || !!me?.instance_admin} onChange={() => void recipe.reload()} />

      <Columns weights={[2, 3]}>
        <Stack gap={space[5]}>
          <Ingredients lines={data.ingredients} members={members.data} slot={slot} servings={servings} />
          <RecipeSubstitutions householdId={householdId} recipe={data} editable={!data.community || !!me?.instance_admin} onChange={() => void recipe.reload()} />
          <Cahier householdId={householdId} recipe={data} onChange={() => void recipe.reload()} />
          <CommunityCard householdId={householdId} recipe={data} onChange={() => void recipe.reload()} />
          {data.community ? <Discussion householdId={householdId} recipe={data} onChange={() => void recipe.reload()} /> : null}
        </Stack>
        <Steps
          variant={variant}
          householdId={householdId}
          recipe={data}
          onServings={(n) => setServings(Math.min(99, Math.max(1, n)))}
          onChange={() => void recipe.reload()}
        />
      </Columns>
    </Screen>
  );
}

function Meta({ recipe }: { recipe: Recipe }) {
  const season = seasonText(recipe.season_months);
  const { top, bof, flop } = recipe.ratings;
  const rated = [top ? `${top} Top` : null, bof ? `${bof} Bof` : null, flop ? `${flop} Raté` : null].filter(Boolean).join(' · ');
  if (!recipe.community && !recipe.tags.length && !season && !recipe.source && !rated) return null;
  return (
    <Row gap={space[3]}>
      {recipe.community ? <Tag tone="strong" icon="people">Communauté</Tag> : null}
      {recipe.retired ? <Body tone="muted" size={15}>Retirée du catalogue, gardée par tes menus</Body> : null}
      {recipe.tags.map((t) => (
        <Tag key={t}>{t}</Tag>
      ))}
      {season ? <Body tone="muted" size={15}>De saison {season}</Body> : null}
      {recipe.source ? <Body tone="muted" size={15}>{recipe.source}</Body> : null}
      {rated ? <Body tone="muted" size={15}>{rated}</Body> : null}
    </Row>
  );
}

/** Les façons de cuisiner : on bascule, l'écart avec la variante par défaut s'affiche tout de suite. */
function Variants({ recipe, variant, base, onChoose }: { recipe: Recipe; variant: Variant; base: Variant; onChoose: (id: string) => void }) {
  const { palette, fonts, weights } = useTheme();
  const tools = variant.equipment.map((code) => label(equipmentLabels, `equipment.${code}`));
  const missing = variant.missing_equipment.map((code) => label(equipmentLabels, `equipment.${code}`));
  const minutes = variant.timing ? timingMinutes(variant.timing) : { active: variant.active_min, total: variant.total_min };
  return (
    <Card>
      {recipe.variants.length > 1 ? (
        <View accessibilityRole="radiogroup" aria-label="Façon de cuisiner" style={{ flexDirection: 'row', flexWrap: 'wrap', gap: space[2] }}>
          {recipe.variants.map((v) => (
            <Pill
              key={v.id}
              role="radio"
              label={v.label}
              selected={v.id === variant.id}
              onPress={() => onChoose(v.id)}
            />
          ))}
        </View>
      ) : null}
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'baseline', columnGap: space[5], rowGap: space[2] }}>
        <Figure value={formatDuration(minutes.active)} caption={variant.timing?.source === 'computed' ? 'actives pour 4' : 'actives'} />
        <Figure value={formatDuration(minutes.total)} caption="en tout" />
        <Figure value={String(variant.vessels)} caption={variant.vessels > 1 ? 'récipients' : 'récipient'} />
        {variant.id !== base.id ? (
          <Text style={{ fontFamily: fonts.text, fontWeight: weights.medium, fontSize: 17, color: palette.link }}>
            {variantDelta(base, variant)} par rapport à « {base.label} »
          </Text>
        ) : null}
      </View>
      {tools.length ? <Body tone="muted" size={16}>Avec : {tools.join(', ')}</Body> : null}
      {missing.length ? (
        <Body tone="alert" size={16}>
          Il te manque : {missing.join(', ')}.{recipe.variants.length > 1 ? ' Choisis une autre façon de la cuisiner.' : ''}
        </Body>
      ) : null}
    </Card>
  );
}

function Figure({ value, caption }: { value: string; caption: string }) {
  const { palette, fonts, weights } = useTheme();
  return (
    <View style={{ flexDirection: 'row', alignItems: 'baseline', gap: space[1] }}>
      <Text style={{ fontFamily: fonts.title, fontWeight: weights.title, fontSize: 30, color: palette.text }}>{value}</Text>
      <Body tone="muted" size={15}>{caption}</Body>
    </View>
  );
}

/** Le repas prévu : jour, portions, avertissements. */
function Planned({ slot, warnings }: { slot: MenuSlot; warnings: Warning[] }) {
  return (
    <Card>
      <Title level={2}>{`${dayLabel(slot.date, todayIso())} ${mealLabels[slot.meal]}`}</Title>
      <Body tone="muted" size={16}>{servingsLabel(slot)}</Body>
      {slot.timing ? <Body tone="muted" size={16}>{`Pour ce repas : ${timingText(slot.timing)}`}</Body> : null}
      <SlotBadges slot={slot} />
      {slot.note ? <Body size={16}>{slot.note}</Body> : null}
      <Warnings warnings={warnings} />
    </Card>
  );
}

/**
 * Quantités pour tout le foyer (barème de chacun), ou pour le créneau ouvert depuis un menu ; détail par membre à la
 * demande.
 */
function Ingredients({ lines, members, slot, servings }: { lines: RecipeLine[]; members?: Member[]; slot: MenuSlot | null; servings: number | null }) {
  const [detail, setDetail] = useState(false);
  // Des portions choisies sur la page : des portions standard, sans détail par membre.
  const scale = servings != null ? { protein: servings, starch: servings, veg: servings, fat: servings, other: servings } : (slot?.scale ?? null);
  const eaters: Eater[] = servings != null ? [] : slot ? slotEaters(slot) : (members ?? []).map((m) => ({ name: m.name, portions: m.portions }));
  const who = servings != null
    ? `${portionsText(servings)} standard.`
    : slot
    ? `Pour ${servingsLabel(slot)}${eaters.length ? ` : ${eaters.map((e) => e.name).join(', ')}` : ''}.`
    : eaters.length
      ? `Pour le foyer : ${eaters.map((e) => e.name).join(', ')}.`
      : 'Pour une portion standard : ajoute les membres du foyer pour avoir les quantités de chacun.';
  return (
    <Card>
      <Title level={2}>Ingrédients</Title>
      <Body tone="muted" size={15}>{who}</Body>
      <View>
        {lines.map((line, i) => (
          <IngredientRow key={`${line.ingredient}-${i}`} line={line} eaters={eaters} scale={scale} detail={detail} last={i === lines.length - 1} />
        ))}
      </View>
      {eaters.length > 1 ? (
        <Pressable onPress={() => setDetail(!detail)} accessibilityRole="button" style={{ alignSelf: 'flex-start', paddingVertical: space[2] }}>
          <Body size={16} style={{ textDecorationLine: 'underline' }}>{detail ? 'Masquer le détail par membre' : 'Voir le détail par membre'}</Body>
        </Pressable>
      ) : null}
    </Card>
  );
}

function IngredientRow({ line, eaters, scale, detail, last }: { line: RecipeLine; eaters: Eater[]; scale: MenuSlot['scale'] | null; detail: boolean; last: boolean }) {
  const { palette, fonts, weights } = useTheme();
  // Pour un créneau ou des portions choisies, le total vient du multiplicateur (qui tient compte d'un nombre fixé) ;
  // le détail, des mangeurs.
  const byEater = scaleLine(line, eaters);
  const scaled = scale ? { total: scaleWith(line, scale).total, perEater: byEater.perEater } : byEater;
  // La forme d'achat seulement quand elle change les courses : sec va de soi (riz, épices).
  const shown = line.state === 'frozen' || line.state === 'canned' || line.state === 'cooked';
  const notes = [shown ? ingredientStates[line.state].toLowerCase() : null, line.optional ? 'facultatif' : null, line.note]
    .filter(Boolean)
    .join(' ; ');
  return (
    <View style={{ paddingVertical: space[3], gap: 2, borderBottomWidth: last ? 0 : 1, borderBottomColor: palette.line }}>
      <View style={{ flexDirection: 'row', alignItems: 'baseline', gap: space[3] }}>
        <Text style={{ flex: 1, fontFamily: fonts.text, fontWeight: weights.medium, fontSize: 17, color: palette.text }}>{line.name}</Text>
        <Text style={{ fontFamily: fonts.text, fontWeight: weights.strong, fontSize: 18, color: line.qty == null ? palette.muted : palette.text, fontVariant: ['tabular-nums'] }}>
          {formatQuantity(scaled.total, line.unit)}
        </Text>
      </View>
      {notes ? <Body tone="muted" size={14}>{notes}</Body> : null}
      {detail && scaled.perEater.length ? (
        <Body tone="muted" size={14}>
          {scaled.perEater.map((e) => `${e.name} ${formatQuantity(e.qty, line.unit)}`).join(', ')}
        </Body>
      ) : null}
    </View>
  );
}

/** Le cahier du foyer : les notes sur la recette entière (celles d'une étape sont sous l'étape). */
function Cahier({ householdId, recipe, onChange }: { householdId: string; recipe: Recipe; onChange: () => void }) {
  const [writing, setWriting] = useState(false);
  // Le cahier : les notes privées du foyer ; les commentaires de la communauté sont dans « Discussions ».
  const notes = recipe.notes.filter((n) => !n.element_key && n.visibility === 'household');
  return (
    <Card>
      <Row style={{ justifyContent: 'space-between' }}>
        <Title level={2}>Le cahier du foyer</Title>
        {!writing ? <Button kind="quiet" label="Noter" onPress={() => setWriting(true)} /> : null}
      </Row>
      {!notes.length && !writing ? (
        <Body tone="muted" size={15}>
          Vos notes sur la recette, pour le foyer seulement. Sur une étape : « Noter » sous l’étape, ou « Alexa, remarque » en
          cuisinant.
        </Body>
      ) : null}
      <Notes notes={notes} householdId={householdId} community={recipe.community} onChange={onChange} />
      {writing ? (
        <NoteForm
          householdId={householdId}
          slug={recipe.slug}
          onDone={() => {
            setWriting(false);
            onChange();
          }}
        />
      ) : null}
    </Card>
  );
}

/** Notes d'une phase et de ses gestes. */
function notesOf(notes: Feedback[], keys: string[]): Feedback[] {
  return notes.filter((n) => n.element_key && keys.includes(n.element_key));
}

/** Le déroulé : les phases du mode rapide, numérotées, et leurs gestes à déplier ; les notes du cahier sous l'étape. */
function Steps({ variant, householdId, recipe, onServings, onChange }: { variant: Variant; householdId: string; recipe: Recipe; onServings: (n: number) => void; onChange: () => void }) {
  const { palette, fonts, weights } = useTheme();
  const [open, setOpen] = useState<number | null>(null);
  const [writing, setWriting] = useState<string | null>(null);
  const [proposing, setProposing] = useState<string | null>(null);
  const servings = recipe.rendered_servings;
  const badge = unrenderedText(recipe.unrendered);
  return (
    <Card>
      <Row style={{ justifyContent: 'space-between' }}>
        <Title level={2}>Déroulé</Title>
        {servings != null ? (
          <Row gap={space[1]}>
            <Button kind="quiet" label="−" accessibilityLabel="Une portion de moins" disabled={servings <= 1} onPress={() => onServings(servings - 1)} />
            <Body size={16}>{portionsText(servings)}</Body>
            <Button kind="quiet" label="+" accessibilityLabel="Une portion de plus" disabled={servings >= 99} onPress={() => onServings(servings + 1)} />
          </Row>
        ) : null}
      </Row>
      {badge ? (
        <Tag tone="warn" icon="note">
          {badge}
        </Tag>
      ) : null}
      <View style={{ gap: space[5] }}>
        {variant.phases.map((phase, i) => (
          <View key={`${variant.id}-${i}`} style={{ flexDirection: 'row', gap: space[4] }}>
            <Text style={{ width: 36, fontFamily: fonts.title, fontWeight: weights.title, fontSize: 30, lineHeight: 34, color: palette.link }}>{i + 1}</Text>
            <View style={{ flex: 1, gap: space[2] }}>
              <Row gap={space[2]}>
                <Text style={{ fontFamily: fonts.title, fontWeight: weights.title, fontSize: 19, lineHeight: 25, color: palette.text }}>{phase.title}</Text>
                {phase.day_offset < 0 ? <Tag>{phase.day_offset === -1 ? 'La veille' : `${-phase.day_offset} jours avant`}</Tag> : null}
                {phase.timer_s ? <Tag>{formatDuration(Math.round(phase.timer_s / 60))}</Tag> : null}
                {notesOf(recipe.notes, [phase.key])
                  .map((n) => changeText(n.changes))
                  .filter(Boolean)
                  .map((c) => (
                    <Tag key={c} tone="warn" icon="note">
                      {c}
                    </Tag>
                  ))}
              </Row>
              <Body size={17}>{phase.rendered?.text ?? phase.text}</Body>
              <Notes notes={notesOf(recipe.notes, [phase.key, ...phase.steps.map((s) => s.key)])} householdId={householdId} community={recipe.community} onChange={onChange} />
              {proposing === phase.key ? (
                <ProposalForm
                  householdId={householdId}
                  recipe={recipe}
                  phase={phase}
                  onDone={() => {
                    setProposing(null);
                    onChange();
                  }}
                />
              ) : null}
              {recipe.community && proposing !== phase.key && writing !== phase.key ? (
                <Pressable onPress={() => setProposing(phase.key)} accessibilityRole="button" style={{ alignSelf: 'flex-start', paddingVertical: space[1] }}>
                  <Body tone="muted" size={15} style={{ textDecorationLine: 'underline' }}>Proposer un changement à la communauté</Body>
                </Pressable>
              ) : null}
              {proposing === phase.key ? null : writing === phase.key ? (
                <NoteForm
                  householdId={householdId}
                  slug={recipe.slug}
                  elementKey={phase.key}
                  timer={!!phase.timer_s}
                  onDone={() => {
                    setWriting(null);
                    onChange();
                  }}
                />
              ) : (
                <Pressable onPress={() => setWriting(phase.key)} accessibilityRole="button" style={{ alignSelf: 'flex-start', paddingVertical: space[1] }}>
                  <Body tone="muted" size={15} style={{ textDecorationLine: 'underline' }}>Noter sur cette étape</Body>
                </Pressable>
              )}
              {phase.steps.length ? (
                <Pressable onPress={() => setOpen(open === i ? null : i)} accessibilityRole="button" style={{ alignSelf: 'flex-start', paddingVertical: space[1] }}>
                  <Body tone="muted" size={15} style={{ textDecorationLine: 'underline' }}>
                    {open === i ? 'Replier les gestes' : `Pas à pas : ${phase.steps.length} geste${phase.steps.length > 1 ? 's' : ''}`}
                  </Body>
                </Pressable>
              ) : null}
              {open === i ? (
                <View style={{ gap: space[2], paddingLeft: space[3], borderLeftWidth: 2, borderLeftColor: palette.line }}>
                  {phase.steps.map((step, j) => (
                    <Body key={j} size={16}>
                      {step.rendered?.text ?? step.text}
                      {step.timer_s ? ` (${formatDuration(Math.max(1, Math.round(step.timer_s / 60)))})` : ''}
                      {step.video_url ? ' ▶ geste en vidéo' : ''}
                    </Body>
                  ))}
                </View>
              ) : null}
            </View>
          </View>
        ))}
      </View>
    </Card>
  );
}
