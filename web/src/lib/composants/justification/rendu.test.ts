// Rendu du tableau des mouvements à justifier avec des libellés hostiles (compilation Svelte pour
// le serveur, sans navigateur) : le libellé d'un relevé est rendu **comme du texte**, isolé, avec
// ses alertes, jamais comme du balisage.

import assert from 'node:assert/strict';
import { register } from 'node:module';
import { test } from 'node:test';
import type { Tableau } from '#lib/api/mouvements-justifier.ts';
import { lireUuid, type Uuid } from '#lib/api/types.ts';

register('../../../test-support/svelte-hooks.ts', import.meta.url);
const { render } = await import('svelte/server');
const { default: TableauMouvements } = await import('./TableauMouvements.svelte');

const u = (n: number): Uuid => {
	const v = lireUuid(`00000000-0000-4000-8000-${String(n).padStart(12, '0')}`);
	if (v === null) throw new Error('uuid');
	return v;
};
const regional = { langue: 'fr', devise: 'XOF', decimales: 0, fuseau: 'UTC', pays: 'ZZ' } as never;
const echappe = (texte: string): string => texte.replaceAll('&', '&amp;').replaceAll('<', '&lt;');

function gestionnaires(html: string): [string, string][] {
	const trouves: [string, string][] = [];
	for (const balise of html.matchAll(/<[a-z][^>]*>/g)) {
		for (const a of balise[0].matchAll(/\s(on[a-z]+)="([^"]*)"/g)) trouves.push([a[1], a[2]]);
	}
	return trouves;
}

const HOSTILES = [
	'<script>alert(1)</script>',
	'<img src=x onerror=alert(1)>',
	'\u202Eevitcejni <b>gras',
	'=HYPERLINK("http://x")',
	'😀👩‍👩‍👧‍👦 <svg onload=alert(1)>'
];

const tableau = (libelle: string, surcharge: Partial<Tableau> = {}): Tableau => ({
	synthese: [
		{
			periode: null,
			devise: 'EUR',
			etat: 'aucune',
			lignes: 1,
			entrees: '0',
			sorties: '-10',
			demandes: 0,
			reponses: 0,
			pieces: 0
		}
	],
	synthese_complete: true,
	lignes: [
		{
			id: u(10),
			date: '2026-03-15',
			montant: '-10',
			montant_releve: '-10',
			devise: 'EUR',
			libelle,
			alertes: [{ champ: 'libelle', code: 'libelle_formule' }],
			compte_tresorerie: { id: u(11), nom: libelle, compte: '521', journal: 'BQ' },
			periode: null,
			etat: 'aucune',
			demande: null
		}
	],
	total: 1,
	suivant: null,
	...surcharge
});

const rendre = (t: Tableau): string =>
	render(TableauMouvements, {
		props: {
			cabinet: u(1),
			dossier: u(2),
			regional,
			exercices: [],
			filtres: {
				exercice: null,
				periode: null,
				etat: null,
				devise: null
			},
			initiale: t
		}
	}).body;

for (const hostile of HOSTILES) {
	test(`le libellé hostile est du texte isolé avec ses alertes : ${hostile.slice(0, 20)}`, () => {
		const html = rendre(tableau(hostile));
		assert.ok(html.includes(`dir="auto">${echappe(hostile)}</span>`));
		assert.equal(html.includes('<script>'), false);
		assert.equal(html.includes('<img'), false);
		assert.equal(html.includes('<svg'), false);
		assert.deepEqual(gestionnaires(html), []);
		assert.ok(html.includes('formule de tableur'));
	});
}

test('un montant dans une autre devise que celle du dossier garde sa devise', () => {
	const html = rendre(tableau('Virement'));
	assert.ok(html.includes('EUR'));
	assert.equal(html.includes('XOF'), false);
});

test('le bouton de suite n’apparaît qu’avec un curseur', () => {
	assert.equal(rendre(tableau('a')).includes('Charger la suite'), false);
	assert.ok(rendre(tableau('a', { suivant: '2026-03-15_' + u(10) })).includes('Charger la suite'));
});

test('une synthèse tronquée est signalée', () => {
	assert.ok(rendre(tableau('a', { synthese_complete: false })).includes('tronquée'));
});
