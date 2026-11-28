import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { CompteLettrage, Lettrage, LigneLettrable } from './api/lettrage.ts';
import type { Uuid } from './api/types.ts';
import {
	aDeuxCotes,
	baculerTout,
	basculer,
	cleLigne,
	ecartSelection,
	ecrituresOuvertes,
	estOuverte,
	fusionnerPages,
	lettragesTries,
	lignesAffichees,
	lignesChoisies,
	refsDe,
	selectionRestante
} from './lettrage.ts';

const id = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}` as Uuid;

function ligne(
	n: number,
	sens: 'debit' | 'credit',
	montant: string,
	residuel = montant,
	position = 1
): LigneLettrable {
	return {
		ecriture: id(n),
		numero: `OD-2026-${String(n).padStart(6, '0')}`,
		position,
		date: '2026-03-01',
		sens,
		montant,
		residuel,
		lettres: [],
		tiers: id(99)
	};
}

describe('sélection', () => {
	it('basculer ne modifie pas la sélection reçue', () => {
		const vide = new Set<string>();
		const a = basculer(vide, 'x:1');
		assert.equal(vide.size, 0);
		assert.deepEqual([...a], ['x:1']);
		assert.deepEqual([...basculer(a, 'x:1')], []);
	});

	it('tout choisir et tout retirer, sans toucher aux autres lignes', () => {
		const a = baculerTout(new Set(['z:1']), ['x:1', 'y:1'], true);
		assert.deepEqual([...a].sort(), ['x:1', 'y:1', 'z:1']);
		assert.deepEqual([...baculerTout(a, ['x:1', 'y:1'], false)], ['z:1']);
	});

	it('les lignes choisies gardent l’ordre de l’affichage', () => {
		const l = [ligne(1, 'debit', '10'), ligne(2, 'credit', '10'), ligne(3, 'debit', '5')];
		const choisies = lignesChoisies(l, new Set([cleLigne(l[2]!), cleLigne(l[0]!)]));
		assert.deepEqual(
			choisies.map((x) => x.numero),
			[l[0]!.numero, l[2]!.numero]
		);
		assert.deepEqual(refsDe(choisies), [
			{ ecriture: id(1), position: 1 },
			{ ecriture: id(3), position: 1 }
		]);
	});

	it('la sélection ne garde que les lignes encore présentes après une relecture', () => {
		const l = [ligne(1, 'debit', '10')];
		assert.deepEqual(
			[...selectionRestante(new Set([cleLigne(l[0]!), 'disparue:1']), l)],
			[cleLigne(l[0]!)]
		);
	});

	it('les deux sens sont requis pour activer le bouton', () => {
		assert.equal(aDeuxCotes([ligne(1, 'debit', '1'), ligne(2, 'debit', '1')]), false);
		assert.equal(aDeuxCotes([ligne(1, 'debit', '1'), ligne(2, 'credit', '1')]), true);
	});
});

describe('écart indicatif', () => {
	it('somme les résiduels par sens en décimal exact', () => {
		const e = ecartSelection([
			ligne(1, 'debit', '1000', '0.1'),
			ligne(2, 'debit', '1000', '0.2'),
			ligne(3, 'credit', '1000', '0.3')
		]);
		// Avec des flottants, 0.1 + 0.2 - 0.3 ne vaudrait pas zéro.
		assert.equal(e.debit, '0.3');
		assert.equal(e.credit, '0.3');
		assert.equal(e.difference, '0');
		assert.equal(e.cote, 'aucun');
	});

	it('dit quel côté dépasse, sur de grands montants', () => {
		const e = ecartSelection([
			ligne(1, 'debit', '99999999999999999999', '99999999999999999999'),
			ligne(2, 'credit', '99999999999999999998.5', '99999999999999999998.5')
		]);
		assert.equal(e.difference, '0.5');
		assert.equal(e.cote, 'debit');
		const f = ecartSelection([ligne(1, 'debit', '100', '100'), ligne(2, 'credit', '250', '250')]);
		assert.equal(f.difference, '150');
		assert.equal(f.cote, 'credit');
	});

	it('une sélection vide a un écart nul', () => {
		assert.deepEqual(ecartSelection([]), {
			debit: '0',
			credit: '0',
			difference: '0',
			cote: 'aucun'
		});
	});
});

describe('lignes ouvertes', () => {
	it('une ligne est ouverte tant que le résiduel du serveur n’est pas nul', () => {
		assert.equal(estOuverte(ligne(1, 'debit', '10', '0')), false);
		assert.equal(estOuverte(ligne(1, 'debit', '10', '0.001')), true);
		const l = [ligne(1, 'debit', '10', '0'), ligne(2, 'debit', '10', '4')];
		assert.equal(lignesAffichees(l, false).length, 1);
		assert.equal(lignesAffichees(l, true).length, 2);
	});

	it('les écritures à suivre sont distinctes, dans l’ordre, avec le numéro de toutes les lignes lues', () => {
		const l = [
			ligne(1, 'debit', '10', '4', 1),
			ligne(1, 'debit', '10', '4', 2),
			ligne(2, 'credit', '10', '0'),
			ligne(3, 'credit', '10', '10')
		];
		const { ids, numeros } = ecrituresOuvertes(l);
		assert.deepEqual(ids, [id(1), id(3)]);
		assert.equal(numeros.get(id(2)), 'OD-2026-000002');
	});
});

describe('pages et lettres', () => {
	const compte = (lignes: LigneLettrable[], lettrages: Lettrage[] = []): CompteLettrage => ({
		compte: { id: id(500), numero: '411000' },
		lignes,
		lettrages
	});
	const lettrage = (n: number, date: string, rompu = false): Lettrage => ({
		id: id(700 + n),
		lettre: 'A',
		date,
		origine: 'manuelle',
		auteur: null,
		total: false,
		date_effet: null,
		rupture: rompu ? { id: id(800 + n), date, auteur: id(1), motif: 'm' } : null,
		liens: []
	});

	it('fusionne les pages sans doublon et sans modifier les entrées', () => {
		const p1 = [compte([ligne(1, 'debit', '10')], [lettrage(1, '2026-03-01')])];
		const p2 = [
			compte([ligne(1, 'debit', '10'), ligne(2, 'credit', '10')], [lettrage(1, '2026-03-01', true)])
		];
		const fusion = fusionnerPages(p1, p2);
		assert.equal(fusion.length, 1);
		assert.equal(fusion[0]!.lignes.length, 2);
		// Le lettrage cité deux fois n'apparaît qu'une fois ; la page la plus récente l'emporte.
		assert.equal(fusion[0]!.lettrages.length, 1);
		assert.notEqual(fusion[0]!.lettrages[0]!.rupture, null);
		assert.equal(p1[0]!.lignes.length, 1);
		assert.equal(p1[0]!.lettrages[0]!.rupture, null);
	});

	it('trie les lettres non rompues d’abord, les plus récentes en tête', () => {
		const tri = lettragesTries([
			lettrage(1, '2026-03-01', true),
			lettrage(2, '2026-03-02'),
			lettrage(3, '2026-03-05')
		]);
		assert.deepEqual(
			tri.map((l) => l.id),
			[id(703), id(702), id(701)]
		);
	});
});
