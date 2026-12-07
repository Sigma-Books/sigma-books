import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { chercher, fixerLangue } from '../i18n/index.ts';
import { client, json } from './client-de-test.ts';
import { ErreurApi, traduireReponse } from './erreurs.ts';
import { messageMetier } from './messages.ts';
import {
	estEtatRapprochement,
	estPageSuggestions,
	estPointageCree,
	figerEtat,
	lireEtat,
	lireLignesComptables,
	lireSuggestions,
	listerEtatsFiges,
	listerPointages,
	MOTIFS_RAPPROCHEMENT,
	pointer,
	pointerPropositions,
	rompre
} from './rapprochement.ts';
import type { Uuid } from './types.ts';

const CABINET = '0b0f6c43-7c47-4a43-9d1e-2f4f6f0a1b2c' as Uuid;
const DOSSIER = '11111111-2222-4333-8444-555555555555' as Uuid;
const A = '22222222-2222-4222-8222-222222222222';
const B = '33333333-3333-4333-8333-333333333333';
const C = '44444444-4444-4444-8444-444444444444';
const EMPREINTE = 'b'.repeat(64);

const POINTAGE = {
	id: A,
	compte_tresorerie: B,
	rang: 3,
	date: '2026-03-05',
	origine: 'manuelle',
	auteur: C,
	montant: '1500.5',
	releve: [{ ligne: A, montant: '1500.5', residuel: '0' }],
	ecritures: [{ ecriture: B, position: 2, montant: '1500.5', residuel: '0' }],
	rupture: null
};
const ETAT = {
	compte_tresorerie: B,
	compte: '521-01',
	devise: 'ZZD',
	date: '2026-03-31',
	depart: '2026-03-01',
	rang_registre: 4,
	rang_imports: 1,
	rang_chaine: 9,
	ouverture: { releve: '0', releve_source: 'declare', comptable: '200' },
	solde_releve: '1000',
	solde_comptable: '1200',
	non_pointe_releve: '0',
	non_pointe_comptable: '0',
	ecart: '200',
	ecart_nul: false,
	releves: [A],
	qualite_releve: 'importe-non-certifie',
	suspens_releve: [
		{
			ligne: A,
			date: '2026-03-30',
			libelle: '=CMD()',
			reference: null,
			montant: '-30',
			non_pointe: '-30',
			alertes: [{ champ: 'libelle', code: 'libelle_formule' }]
		}
	],
	suspens_comptable: [],
	avertissements: ['ouvertures_discordantes', 'a_nouveaux_presents']
};

describe('pointage', () => {
	it('pointe : montant par lien seulement si partiel, réponse avec résiduel et avertissements', async () => {
		const { api, appels } = client(() =>
			json({ ...POINTAGE, partiel: false, avertissements: [] }, 201)
		);
		const r = await pointer(api, CABINET, DOSSIER, B, {
			releve: [{ ligne: A, montant: '1500.5' }],
			ecritures: [{ ecriture: B, position: 2 }]
		});
		assert.equal(r.releve[0]?.residuel, '0');
		assert.deepEqual(appels[0]?.corps, {
			releve: [{ ligne: A, montant: '1500.5' }],
			ecritures: [{ ecriture: B, position: 2 }]
		});
		assert.ok(appels[0]?.chemin.endsWith(`/rapprochement/comptes/${B}/pointages`));
		assert.ok(!estPointageCree({ ...POINTAGE, partiel: false, avertissements: ['<b>'] }));
		assert.ok(
			!estPointageCree({ ...POINTAGE, montant: 1500.5, partiel: false, avertissements: [] })
		);
	});

	it('refuse un identifiant libre dans le chemin ou le corps', () => {
		const { api } = client(() => json({}));
		assert.throws(() => rompre(api, CABINET, DOSSIER, '../x', 'm'), TypeError);
		assert.throws(
			() => pointer(api, CABINET, DOSSIER, B, { releve: [{ ligne: 'x' }], ecritures: [] }),
			TypeError
		);
	});

	it('rupture : motif nettoyé, avertissement pointage_fige rendu', async () => {
		const { api, appels } = client(() =>
			json(
				{
					id: A,
					pointage: B,
					compte_tresorerie: C,
					rang: 5,
					date: '2026-04-02',
					releve: [],
					ecritures: [],
					avertissements: ['pointage_fige']
				},
				201
			)
		);
		const r = await rompre(api, CABINET, DOSSIER, B, '  erreur de saisie ');
		assert.deepEqual(r.avertissements, ['pointage_fige']);
		assert.deepEqual(appels[0]?.corps, { motif: 'erreur de saisie' });
	});

	it('liste les pointages par curseur numérique', async () => {
		const { api, appels } = client(() =>
			json({ compte_tresorerie: B, pointages: [POINTAGE], suivant: 3 })
		);
		const p = await listerPointages(api, CABINET, DOSSIER, B, 10);
		assert.equal(p.suivant, 3);
		assert.match(appels[0]?.chemin ?? '', /\/pointages\?limite=100&apres=10$/);
		assert.throws(() => listerPointages(api, CABINET, DOSSIER, B, -1), TypeError);
	});

	it('pointe les propositions validées, lignes ignorées avec leur code', async () => {
		const { api } = client(() =>
			json(
				{
					pointages: [
						{ pointage: A, rang: 1, ligne_releve: B, ecriture: C, position: 1, montant: '10' }
					],
					ignorees: [{ ligne_releve: C, code: 'residuels_differents' }]
				},
				201
			)
		);
		const r = await pointerPropositions(api, CABINET, DOSSIER, B);
		assert.equal(r.ignorees[0]?.code, 'residuels_differents');
	});
});

describe('suggestions et lignes comptables', () => {
	const SUGGESTIONS = {
		compte_tresorerie: B,
		lignes: [
			{
				ligne: {
					id: A,
					date: '2026-03-01',
					libelle: 'VIR FACTURE',
					reference: null,
					montant: '100',
					residuel: '100',
					alertes: []
				},
				tiers: null,
				niveau: 'certain',
				candidats: [
					{
						ecriture: B,
						position: 1,
						numero: 'VT-2026-000001',
						date: '2026-03-01',
						libelle: 'Facture',
						residuel: '100',
						niveau: 'certain',
						montant_propose: '100'
					}
				]
			}
		],
		suivant: '2026-03-01_22222222-2222-4222-8222-222222222222',
		candidats_tronques: false
	};

	it('lit les suggestions (aucun pointage) et refuse un curseur de forme inattendue', async () => {
		const { api, appels } = client(() => json(SUGGESTIONS));
		const p = await lireSuggestions(api, CABINET, DOSSIER, B);
		assert.equal(p.lignes[0]?.candidats[0]?.niveau, 'certain');
		assert.equal(appels[0]?.methode, 'GET');
		assert.ok(estPageSuggestions(SUGGESTIONS));
		assert.ok(
			!estPageSuggestions({ ...SUGGESTIONS, lignes: [{ ...SUGGESTIONS.lignes[0], niveau: 'sur' }] })
		);
		assert.throws(() => lireSuggestions(api, CABINET, DOSSIER, B, '../x'), TypeError);
		const suite = await lireSuggestions(api, CABINET, DOSSIER, B, SUGGESTIONS.suivant);
		assert.ok(suite);
	});

	it('lit les lignes comptables à pointer', async () => {
		const { api } = client(() =>
			json({
				compte_tresorerie: B,
				lignes: [
					{
						ecriture: A,
						position: 1,
						numero: 'BQ-1',
						date: '2026-03-01',
						libelle: 'x',
						montant: '5',
						residuel: '5'
					}
				],
				suivant: null
			})
		);
		assert.equal((await lireLignesComptables(api, CABINET, DOSSIER, B)).lignes.length, 1);
	});
});

describe('état et figement', () => {
	it('lit l’état à une date : écart, suspens (texte brut) et avertissements', async () => {
		const { api, appels } = client(() => json(ETAT));
		const e = await lireEtat(api, CABINET, DOSSIER, B, '2026-03-31');
		assert.equal(e.ecart_nul, false);
		assert.equal(e.suspens_releve[0]?.libelle, '=CMD()');
		assert.deepEqual(e.avertissements, ['ouvertures_discordantes', 'a_nouveaux_presents']);
		assert.ok(appels[0]?.chemin.endsWith('/etat?date=2026-03-31'));
		assert.throws(() => lireEtat(api, CABINET, DOSSIER, B, '31/03/2026'), TypeError);
		assert.ok(!estEtatRapprochement({ ...ETAT, ecart: 200 }));
		assert.ok(estEtatRapprochement({ ...ETAT, ecart: '0', ecart_nul: true, avertissements: [] }));
	});

	it('fige à une date et rend le figement avec sa pièce', async () => {
		const { api, appels } = client(() =>
			json(
				{
					...ETAT,
					id: A,
					piece: B,
					empreinte: EMPREINTE,
					calcule_le: '2026-04-01T08:00:00.000000Z'
				},
				201
			)
		);
		const f = await figerEtat(api, CABINET, DOSSIER, B, '2026-03-31');
		assert.equal(f.piece, B);
		assert.deepEqual(appels[0]?.corps, { date: '2026-03-31' });
	});

	it('liste les états figés', async () => {
		const { api } = client(() =>
			json({
				compte_tresorerie: B,
				etats: [
					{
						id: A,
						date: '2026-03-31',
						rang_registre: 4,
						rang_imports: 1,
						rang_chaine: 9,
						ouverture_releve: '0',
						ouverture_comptable: '0',
						solde_releve: '1000',
						solde_comptable: '1000',
						non_pointe_releve: '0',
						non_pointe_comptable: '0',
						ecart: '0',
						ecart_nul: true,
						suspens_releve: 0,
						suspens_comptable: 0,
						piece: B,
						empreinte: EMPREINTE,
						fige_par: C,
						fige_le: '2026-04-01T08:00:00.000000Z'
					}
				],
				suivant: null
			})
		);
		assert.equal((await listerEtatsFiges(api, CABINET, DOSSIER, B)).etats[0]?.ecart_nul, true);
	});

	it('une réponse d’une autre forme devient reponse_invalide', async () => {
		const { api } = client(() => json({ compte_tresorerie: B, etats: 'x', suivant: null }));
		await assert.rejects(
			listerEtatsFiges(api, CABINET, DOSSIER, B),
			(e: unknown) => e instanceof ErreurApi && e.code === 'reponse_invalide'
		);
	});
});

describe('messages des refus', () => {
	it('chaque motif du rapprochement est traduit sans rien citer, avec son statut', async () => {
		fixerLangue('fr');
		for (const [motif, statut] of MOTIFS_RAPPROCHEMENT) {
			const erreur = await traduireReponse(json({ erreur: motif }, statut));
			assert.equal(erreur.statut, statut);
			assert.equal(erreur.detail?.motif, motif);
			const message = messageMetier(erreur);
			assert.ok(message !== '' && !message.startsWith('erreur.') && !message.includes('{'), motif);
			assert.ok(chercher(`saisie.motif.${motif}`) !== null, motif);
		}
	});
});
