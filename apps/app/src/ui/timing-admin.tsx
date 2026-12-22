import { errorMessage, type Schemas } from '@chaudron/api';
import { space } from '@chaudron/domain';
import { useState } from 'react';
import { View } from 'react-native';

import { api } from '../lib/api';
import { useLoad } from '../lib/useLoad';
import { Body, Button, Card, ErrorText, Field, Row, Stack, Title } from './index';

type Cut = Schemas['Cut'];
type IngredientPrep = Schemas['IngredientPrep'];

const cuts: Record<Cut, string> = {
  rough: 'Gros morceaux',
  slice: 'Rondelles, bâtonnets',
  dice: 'Dés',
  fine: 'Émincé fin',
  grate: 'Râpé',
  shape: 'Formé (boulettes)',
};

/** « 4 min 10 » */
const duration = (s: number) => {
  const m = Math.floor(s / 60);
  const rest = Math.round(s % 60);
  return m === 0 ? `${rest} s` : rest === 0 ? `${m} min` : `${m} min ${String(rest).padStart(2, '0')}`;
};

/** « réel 4 min 10, barème 3 min (+39 %) » */
const gap = (count: number, measured: number, computed: number) => {
  const percent = computed > 0 ? Math.round((measured / computed - 1) * 100) : null;
  const sign = percent != null && percent > 0 ? '+' : '';
  return `${count} écran${count > 1 ? 's' : ''} · réel ${duration(measured)}, barème ${duration(computed)}${percent != null ? ` (${sign}${percent} %)` : ''}`;
};

/** À revoir › Temps : les écarts mesurés de la découpe, et corriger le barème d'un ingrédient. */
export function TimingAdmin() {
  const review = useLoad(() => api.GET('/api/v1/community/timing'), []);
  const data = review.data;
  const reload = () => void review.reload();
  return (
    <Card style={{ maxWidth: 820 }}>
      <Title level={2}>Temps</Title>
      <Body tone="muted" size={15}>
        Écarts mesurés sur les cuissons suivies pas à pas, au barème seul (sans le rythme des foyers). Une coupe ou un ingrédient ne compte que sur les gestes où il est seul.
      </Body>
      <ErrorText>{review.error}</ErrorText>
      {data ? (
        <Stack gap={space[3]}>
          <Body size={17}>Par coupe</Body>
          {data.cuts.length === 0 ? <Body tone="muted">Pas encore de mesure.</Body> : null}
          {data.cuts.map((c) => (
            <Body key={c.cut} size={16}>{`${cuts[c.cut]} : ${gap(c.count, c.measured_s, c.computed_s)}`}</Body>
          ))}
          <Body size={17}>Par ingrédient</Body>
          {data.ingredients.length === 0 ? <Body tone="muted">Pas encore de mesure.</Body> : null}
          <View style={{ gap: space[2] }}>
            {data.ingredients.map((i) => (
              <PrepRow key={i.id} id={i.id} name={i.name} detail={gap(i.count, i.measured_s, i.computed_s)} prep={i.prep} onSaved={reload} />
            ))}
          </View>
          <Body size={17}>{`Sans barème (${data.missing.length})`}</Body>
          <View style={{ gap: space[2] }}>
            {data.missing.map((i) => (
              <PrepRow key={i.id} id={i.id} name={i.name} detail="Découpé dans une recette : compté zéro." prep={null} onSaved={reload} />
            ))}
          </View>
        </Stack>
      ) : null}
    </Card>
  );
}

const text = (n: number | null | undefined) => (n == null ? '' : String(n).replace('.', ','));
const num = (s: string) => (s.trim() ? Number(s.replace(',', '.')) : null);

function PrepRow({ id, name, detail, prep, onSaved }: { id: string; name: string; detail: string; prep: IngredientPrep | null; onSaved: () => void }) {
  const [open, setOpen] = useState(false);
  const [trim, setTrim] = useState(text(prep?.trim_s_per_kg));
  const [piece, setPiece] = useState(text(prep?.prep_s_per_piece));
  const [hardness, setHardness] = useState(text(prep?.hardness));
  const [error, setError] = useState<string | null>(null);
  const save = async () => {
    const { response, error: failure } = await api.PUT('/api/v1/community/ingredients/{id}/prep', {
      params: { path: { id } },
      body: { trim_s_per_kg: num(trim), prep_s_per_piece: num(piece), hardness: num(hardness), swells: prep?.swells ?? false },
    });
    if (!response.ok) return setError(errorMessage(failure));
    setOpen(false);
    onSaved();
  };
  return (
    <Stack gap={space[1]}>
      <Row gap={space[3]}>
        <View style={{ flex: 1, gap: 2 }}>
          <Body size={16}>{name}</Body>
          <Body tone="muted" size={14}>{detail}</Body>
        </View>
        <Button kind="quiet" label={open ? 'Fermer' : 'Corriger'} onPress={() => setOpen(!open)} />
      </Row>
      {open ? (
        <Stack gap={space[2]}>
          <Field label="Parage (laver, éplucher), en secondes par kilo" value={trim} onChangeText={setTrim} keyboardType="decimal-pad" />
          <Field label="Découpe d’une pièce, en secondes" hint="Pour ce qui se compte à la pièce (oignon, poireau)." value={piece} onChangeText={setPiece} keyboardType="decimal-pad" />
          <Field label="Dureté (1 : normale)" value={hardness} onChangeText={setHardness} keyboardType="decimal-pad" />
          <ErrorText>{error}</ErrorText>
          <Row>
            <Button kind="primary" label="Enregistrer" onPress={() => void save()} />
          </Row>
        </Stack>
      ) : null}
    </Stack>
  );
}
