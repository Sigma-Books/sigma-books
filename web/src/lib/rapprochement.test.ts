import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { LigneComptable, LigneReleveARapprocher } from './api/rapprochement.ts';
import type { Uuid } from './api/types.ts';
import { fixerLangue } from './i18n/index.ts';
import { additionnerSignes, versUnitesSigne } from './montants.ts';
import {
	absolu,
	corpsDepuisSelection,
	ecartPointage,
	estPartiel,
	libelleNiveau,
	ligneDuCandidat,
	messageAvertissementRapprochement,
	messageIgnoree,
	montantRetenu,
	montantsRestants,
	selectionRestante
} from './rapprochement.ts';

const ID = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}` as Uuid;
const releve = (n: number, residuel: string): LigneReleveARapprocher => ({
	id: ID(n),
	date: '2026-03-01',
	libelle: 'VIREMENT',
	reference: null,
	montant: residuel,
	residuel,
	alertes: []
});
const ecriture = (n: number, residuel: string): LigneComptable => ({
	ecriture: ID(n),
	position: 1,
	numero: `BQ-2026-00000${n}`,
	date: '2026-03-01',
	libelle: 'Encaissement',
	montant: residuel,
	residuel
});

describe('montants signés', () => {
	it('somme et conversion exactes, sans flottant', () => {
		assert.equal(additionnerSignes(['0.1', '0.2', '-0.3']), '0');
		assert.equal(additionnerSignes(['-1500.5', '1000']), '-500.5');
		assert.equal(versUnitesSigne('-1.5'), -1500000n);
		assert.equal(additionnerSignes(['x', '2']), '2');
	});
});

describe('sélection du pointage', () => {
	it('le montant retenu est le résiduel, ou le montant saisi avec le signe de la ligne', () => {
		assert.equal(montantRetenu({ residuel: '-100' }), '-100');
		assert.equal(montantRetenu({ residuel: '-100', montant: '40' }), '-40');
		assert.equal(montantRetenu({ residuel: '100', montant: '40' }), '40');
		assert.equal(montantRetenu({ residuel: '100', montant: 'x' }), '100');
	});

	it('un lien plus petit que le résiduel est partiel', () => {
		assert.equal(estPartiel({ residuel: '100' }), false);
		assert.equal(estPartiel({ residuel: '100', montant: '100' }), false);
		assert.equal(estPartiel({ residuel: '-100', montant: '40' }), true);
	});

	it('l’écart indicatif est nul quand les deux côtés se compensent, y compris en partiel', () => {
		assert.equal(ecartPointage([{ residuel: '100' }], [{ residuel: '100' }]).equilibre, true);
		const partiel = ecartPointage([{ residuel: '100', montant: '40' }], [{ residuel: '40' }]);
		assert.equal(partiel.equilibre, true);
		const ecart = ecartPointage([{ residuel: '100' }], [{ residuel: '99.5' }]);
		assert.equal(ecart.equilibre, false);
		assert.equal(ecart.difference, '0.5');
		assert.equal(ecartPointage([], [{ residuel: '1' }]).equilibre, false);
	});

	it('un montant saisi égal ou supérieur au résiduel part tel quel (le serveur tranche) et l’écart le suit', () => {
		const corps = corpsDepuisSelection(
			[{ ligne: releve(1, '100'), montant: '150' }],
			[{ ligne: ecriture(3, '50'), montant: '50' }]
		);
		assert.deepEqual(corps.releve, [{ ligne: ID(1), montant: '150' }]);
		assert.deepEqual(corps.ecritures, [{ ecriture: ID(3), position: 1, montant: '50' }]);
		// L'écart indicatif utilise ce qui part : 150 d'un côté, 50 de l'autre.
		const ecart = ecartPointage(
			[{ residuel: '100', montant: '150' }],
			[{ residuel: '50', montant: '50' }]
		);
		assert.equal(ecart.releve, '150');
		assert.equal(ecart.difference, '100');
		assert.equal(ecart.equilibre, false);
	});

	it('la sélection et les montants ne gardent que les lignes encore présentes après une relecture', () => {
		const sel = selectionRestante(new Set(['a', 'b', 'c']), ['b', 'c', 'd']);
		assert.deepEqual([...sel].sort(), ['b', 'c']);
		assert.deepEqual(montantsRestants({ a: '1', b: '2' }, ['b']), { b: '2' });
	});

	it('le corps n’envoie un montant que s’il est lisible', () => {
		const corps = corpsDepuisSelection(
			[
				{ ligne: releve(1, '100'), montant: '40' },
				{ ligne: releve(2, '10'), montant: '10' }
			],
			[{ ligne: ecriture(3, '50') }]
		);
		assert.deepEqual(corps.releve, [
			{ ligne: ID(1), montant: '40' },
			{ ligne: ID(2), montant: '10' }
		]);
		assert.deepEqual(corps.ecritures, [{ ecriture: ID(3), position: 1 }]);
	});

	it('un candidat se retrouve parmi les lignes lues, sinon null', () => {
		const lues = [ecriture(3, '50')];
		assert.equal(ligneDuCandidat({ ecriture: ID(3), position: 1 }, lues), lues[0]);
		assert.equal(ligneDuCandidat({ ecriture: ID(9), position: 1 }, lues), null);
		assert.equal(absolu('-12.5'), '12.5');
	});
});

describe('messages', () => {
	it('chaque avertissement du serveur a son message, un inconnu le message général', () => {
		fixerLangue('fr');
		for (const code of [
			'pointage_fige',
			'pointage_exercice_clos',
			'ouvertures_discordantes',
			'a_nouveaux_presents',
			'ouverture_releve_inconnue',
			'aucun_releve'
		]) {
			const m = messageAvertissementRapprochement(code);
			assert.ok(!m.includes('ne sait pas expliquer'), code);
		}
		assert.match(messageAvertissementRapprochement('zzz'), /ne sait pas expliquer/);
		assert.match(messageAvertissementRapprochement('ouvertures_discordantes'), /relevé antérieur/);
	});

	it('niveaux et lignes ignorées', () => {
		fixerLangue('fr');
		assert.equal(libelleNiveau('certain'), 'Certain');
		assert.equal(libelleNiveau('a_justifier'), 'À justifier');
		assert.match(messageIgnoree('residuels_differents'), /résiduels/);
		assert.match(messageIgnoree('autre'), /non reconnu/);
	});
});
