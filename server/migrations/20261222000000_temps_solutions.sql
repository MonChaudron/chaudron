-- Temps de préparation, solutions (design-temps.md) : la découpe d'un plat faite la veille, pour ce créneau.
ALTER TABLE menu_slots ADD COLUMN prep_ahead boolean NOT NULL DEFAULT false;
