import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { chercher, fixerLangue } from '../i18n/index.ts';
import { client, json } from './client-de-test.ts';
import { traduireReponse } from './erreurs.ts';
import { messageMetier } from './messages.ts';
import {
	designerComptePrelevement,
	estCodePrelevement,
	estPageReconnaissance,
	lireComptesPrelevement,
	lireReconnaissance,
	listerParametrages,
	listerPropositionsPrelevement,
	MOTIFS_PRELEVEMENTS,
	proposerPrelevements,
	publierParametrage
} from './prelevements.ts';
import type { Uuid } from './types.ts';

const CABINET = '0b0f6c43-7c47-4a43-9d1e-2f4f6f0a1b2c' as Uuid;
const DOSSIER = '11111111-2222-4333-8444-555555555555' as Uuid;
const A = '22222222-2222-4222-8222-222222222222';
const B = '33333333-3333-4333-8333-333333333333';
const C = '44444444-4444-4444-8444-444444444444';
const INSTANT = '2026-03-31T17:00:00.000000Z';

const CONTROLE = {
	code: 'CODE_A',
	version_parametres: 'zz-2025.1',
	statut: 'ecart',
	motif: null,
	taux: '0.5',
	plafond: null,
	a_valider: true,
	assiette: '10000',
	exoneration: {
		code: 'CODE_A-3',
		retenue: false,
		motif: 'seuil_depasse',
		fenetre_non_controlee: false
	},
	attendu_avant_arrondi: '50',
	attendu: '50',
	lu: '49',
	ecart: '-1'
};
const PARAMETRAGE = {
	id: A,
	version: 2,
	actif: true,
	parametrage: {
		prelevements: [{ code: 'CODE_A', role: 'charge_prelevement', exoneration: null }],
		compte_frais: '627'
	},
	empreinte: 'e'.repeat(64),
	cree_par: B,
	cree_le: INSTANT
};

describe('paramétrage et comptes', () => {
	it('liste les paramétrages et publie une version (ajout seul)', async () => {
		const { api, appels } = client((a) =>
			a.methode === 'GET'
				? json({ parametrages: [PARAMETRAGE], suivant: null })
				: json(PARAMETRAGE, 201)
		);
		assert.equal((await listerParametrages(api, CABINET, DOSSIER)).parametrages[0]?.version, 2);
		const corps = {
			actif: true,
			prelevements: [{ code: 'CODE_A', role: 'charge_prelevement' as const, exoneration: null }],
			compte_frais: null
		};
		const v = await publierParametrage(api, CABINET, DOSSIER, A, corps);
		assert.equal(v.version, 2);
		assert.deepEqual(appels[1]?.corps, corps);
		assert.ok(appels[1]?.chemin.endsWith(`/prelevements/regles/${A}`));
	});

	it('la forme d’un code n’est pas devinée côté client : le serveur tranche', () => {
		assert.ok(estCodePrelevement('CODE_A-3'));
		assert.ok(estCodePrelevement('code-minuscule'));
		assert.ok(!estCodePrelevement(''));
		assert.ok(!estCodePrelevement(3));
	});

	it('comptes désignés : aucune suggestion tant que le fiscaliste n’a pas tranché', async () => {
		const reponse = {
			roles: [
				{
					role: 'charge_prelevement',
					designe: null,
					suggestions: [],
					a_confirmer_par: 'fiscaliste'
				},
				{
					role: 'dette_collectee',
					designe: { version: 1, compte: '4421', cree_par: B, cree_le: INSTANT },
					suggestions: [],
					a_confirmer_par: 'fiscaliste'
				}
			]
		};
		const { api, appels } = client(() => json(reponse));
		const r = await lireComptesPrelevement(api, CABINET, DOSSIER);
		assert.equal(r.roles[0]?.designe, null);
		await designerComptePrelevement(api, CABINET, DOSSIER, 'dette_collectee', ' 4421 ');
		assert.deepEqual(appels[1]?.corps, { role: 'dette_collectee', compte: '4421' });
	});
});

describe('reconnaissance et propositions', () => {
	const PAGE = {
		import: A,
		lignes: [
			{
				ligne_releve: B,
				ligne: 3,
				date: '2026-03-01',
				montant: '10000',
				statut: 'a_proposer',
				reconnue: true,
				regle: C,
				regle_version: 1,
				parametrage_version: 2,
				controles: [CONTROLE]
			}
		],
		suivant: null
	};

	it('lit la reconnaissance et le contrôle (attendu, lu, écart) tels que le serveur les rend', async () => {
		const { api, appels } = client(() => json(PAGE));
		const p = await lireReconnaissance(api, CABINET, DOSSIER, A, 100);
		assert.equal(p.lignes[0]?.controles[0]?.ecart, '-1');
		assert.match(appels[0]?.chemin ?? '', /\/reconnaissance\?limite=100&apres=100$/);
		assert.ok(estPageReconnaissance(PAGE));
		assert.ok(!estPageReconnaissance({ ...PAGE, lignes: [{ ...PAGE.lignes[0], montant: 10000 }] }));
		assert.throws(() => lireReconnaissance(api, CABINET, DOSSIER, '../x'), TypeError);
	});

	it('propose une opération : paiement, prélèvements et frais rattachés (aucun montant envoyé)', async () => {
		const reponse = {
			propositions: [
				{
					id: A,
					brouillon: B,
					paiement: C,
					regle: A,
					regle_version: 1,
					parametrage_version: 2,
					version_parametres: null,
					lignes: [{ ligne_releve: C, ligne: 3, nature: 'paiement', code: null, montant: '10000' }],
					controles: [CONTROLE]
				}
			],
			ignorees: [{ paiement: B, ligne: 4, code: 'dates_differentes' }],
			avertissements: []
		};
		const { api, appels } = client(() => json(reponse, 201));
		const r = await proposerPrelevements(api, CABINET, DOSSIER, A, [
			{ paiement: C, prelevements: [{ code: 'CODE_A', ligne: B }], frais: [A] }
		]);
		assert.equal(r.ignorees[0]?.code, 'dates_differentes');
		assert.deepEqual(appels[0]?.corps, {
			operations: [{ paiement: C, prelevements: [{ code: 'CODE_A', ligne: B }], frais: [A] }]
		});
		assert.ok(JSON.stringify(appels[0]?.corps).includes('montant') === false);
	});

	it('sans opérations : corps vide ; liste les propositions inscrites', async () => {
		const { api, appels } = client(() => json({ propositions: [], suivant: null }));
		await listerPropositionsPrelevement(api, CABINET, DOSSIER, A);
		assert.match(appels[0]?.chemin ?? '', /\/propositions\?import=[0-9a-f-]+&limite=50$/);
		const c2 = client(() => json({ propositions: [], ignorees: [], avertissements: [] }, 201));
		await proposerPrelevements(c2.api, CABINET, DOSSIER, A);
		assert.deepEqual(c2.appels[0]?.corps, {});
	});

	it('refus en bloc : comptes non désignés (409) et opérations ignorées', async () => {
		fixerLangue('fr');
		const e = await traduireReponse(
			json(
				{
					erreur: 'prelevement_aucune_proposition',
					ignorees: [{ paiement: B, ligne: 4, code: 'non_reconnue' }]
				},
				409
			)
		);
		assert.deepEqual(e.detail?.ignorees, [{ ligne: 4, code: 'non_reconnue' }]);
		const e2 = await traduireReponse(json({ erreur: 'prelevement_compte_non_designe' }, 409));
		assert.match(messageMetier(e2), /désign/);
	});
});

describe('messages des refus', () => {
	it('chaque motif des prélèvements est traduit sans rien citer, avec son statut', async () => {
		fixerLangue('fr');
		for (const [motif, statut] of MOTIFS_PRELEVEMENTS) {
			const erreur = await traduireReponse(json({ erreur: motif }, statut));
			assert.equal(erreur.statut, statut);
			const message = messageMetier(erreur);
			assert.ok(message !== '' && !message.startsWith('erreur.') && !message.includes('{'), motif);
			assert.ok(chercher(`saisie.motif.${motif}`) !== null, motif);
		}
	});
});
