import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { chercher, fixerLangue } from '../i18n/index.ts';
import { client, json } from './client-de-test.ts';
import { ErreurApi, traduireReponse } from './erreurs.ts';
import { messageMetier } from './messages.ts';
import {
	analyserDepot,
	creerRegle,
	deposerReleve,
	estAnalyse,
	estLigneReleve,
	importerDepot,
	listerLignesReleve,
	MOTIFS_RELEVES,
	nomReleveSur,
	proposerBrouillons
} from './releves.ts';
import type { Uuid } from './types.ts';

const CABINET = '0b0f6c43-7c47-4a43-9d1e-2f4f6f0a1b2c' as Uuid;
const DOSSIER = '11111111-2222-4333-8444-555555555555' as Uuid;
const A = '22222222-2222-4222-8222-222222222222';
const B = '33333333-3333-4333-8333-333333333333';
const C = '44444444-4444-4444-8444-444444444444';
const EMPREINTE = 'a'.repeat(64);
const INSTANT = '2026-03-31T17:00:00.000000Z';

const DEPOT = {
	id: A,
	compte_tresorerie: B,
	piece: C,
	empreinte: EMPREINTE,
	taille: 120,
	nom: 'releve.csv',
	statut_probant: 'importe_non_certifie',
	ecartee: false,
	depose_par: B,
	depose_le: INSTANT
};
const LIGNE = {
	id: A,
	import: B,
	ligne: 2,
	date: '2026-03-01',
	date_valeur: null,
	libelle: '=HYPERLINK("http://x")',
	reference: null,
	montant: '-1500.5',
	solde: null,
	devise: null,
	identifiant_transaction: null,
	alertes: [{ champ: 'libelle', code: 'libelle_formule' }],
	empreinte: EMPREINTE,
	rang: 1,
	confirmee: false,
	statut: 'a_proposer',
	proposition: null
};

describe('dépôt', () => {
	it('le nom d’origine est nettoyé, borné et sans chemin', () => {
		assert.equal(nomReleveSur('a/b\\c\u0000.csv'), 'a_b_c.csv');
		assert.ok(new TextEncoder().encode(nomReleveSur('é'.repeat(300))).length <= 255);
	});

	it('envoie le fichier brut avec son empreinte, jamais dans l’adresse', async () => {
		const { api, appels } = client(() => json(DEPOT, 201));
		const fichier = new File(
			['Date;Libellé;Montant\n01/03/2026;LOYER;-1500,5\n'],
			'releve mars.csv',
			{
				type: 'text/csv'
			}
		);
		const r = await deposerReleve(api, CABINET, DOSSIER, B, fichier);
		assert.equal(r.doublon, false);
		const chemin = appels[0]?.chemin ?? '';
		assert.match(
			chemin,
			/\/releves\/comptes\/[0-9a-f-]+\/depots\?empreinte=[0-9a-f]{64}&nom=releve\+mars\.csv$/
		);
		assert.ok(!chemin.includes('LOYER'));
	});

	it('un fichier déjà déposé rend les dépôts précédents', async () => {
		const { api } = client(() => json({ doublon: true, depots: [DEPOT] }));
		const r = await deposerReleve(api, CABINET, DOSSIER, B, new File(['x'], 'r.csv'));
		assert.ok(r.doublon);
		if (r.doublon) assert.equal(r.depots.length, 1);
	});

	it('les refus 413, 415 et 422 sont rendus tels quels', async () => {
		fixerLangue('fr');
		for (const [statut, corps] of [
			[413, { erreur: 'corps_trop_grand' }],
			[415, { erreur: 'type_non_admis' }],
			[422, { erreur: 'releve_ligne_trop_longue', ligne: 12 }]
		] as const) {
			const { api } = client(() => json(corps, statut));
			await assert.rejects(
				deposerReleve(api, CABINET, DOSSIER, B, new File(['x'], 'r.csv')),
				(e) => {
					assert.ok(e instanceof ErreurApi);
					assert.equal(e.statut, statut);
					return true;
				}
			);
		}
		const erreur = await traduireReponse(
			json({ erreur: 'releve_ligne_trop_longue', ligne: 12 }, 422)
		);
		assert.equal(erreur.detail?.ligne, 12);
	});
});

describe('analyse, import et lignes', () => {
	const ANALYSE = {
		depot: A,
		profil: B,
		version: 1,
		empreinte: EMPREINTE,
		statut_probant: 'importe_non_certifie',
		colonnes: [{ champ: 'date', rang: 0, titre: 'Date' }],
		nombre_lignes: 1,
		totaux: { entrees: '0', sorties: '-1500.5', net: '-1500.5' },
		premiere_date: '2026-03-01',
		derniere_date: '2026-03-01',
		premier_solde: null,
		dernier_solde: null,
		nombre_alertes: 1,
		alertes: [{ ligne: 2, champ: 'libelle', code: 'libelle_formule' }],
		lignes: [{ ...LIGNE, alertes: LIGNE.alertes }]
	};

	it('l’aperçu garde un libellé à formule tel quel, avec son alerte', async () => {
		const { api, appels } = client(() => json(ANALYSE));
		const a = await analyserDepot(api, CABINET, DOSSIER, A, B, { version: 2, lignes: 20 });
		assert.equal(a.lignes[0]?.libelle, '=HYPERLINK("http://x")');
		assert.equal(a.lignes[0]?.alertes[0]?.code, 'libelle_formule');
		assert.match(appels[0]?.chemin ?? '', /\/analyse\/[0-9a-f-]+\?version=2&lignes=20$/);
		assert.ok(estAnalyse(ANALYSE));
		assert.ok(!estAnalyse({ ...ANALYSE, totaux: { entrees: 1, sorties: '0', net: '0' } }));
	});

	it('l’import envoie les soldes et les rangs confirmés, rend doublons et avertissements', async () => {
		const reponse = {
			import: {
				id: A,
				compte_tresorerie: B,
				depot: C,
				profil: B,
				profil_version: 1,
				empreinte: EMPREINTE,
				rang: 1,
				solde_debut: '0',
				solde_fin: '-1500.5',
				source_soldes: 'declares',
				premiere_date: '2026-03-01',
				derniere_date: '2026-03-01',
				lignes_lues: 2,
				lignes_importees: 1,
				lignes_ignorees: 1,
				lignes_confirmees: 0,
				statut_probant: 'importe_non_certifie',
				importe_par: B,
				importe_le: INSTANT
			},
			ignorees: { nombre: 1, lignes: [{ ligne: 3, ligne_releve: C }] },
			confirmees: [],
			avertissements: [
				{ code: 'lignes_deja_importees', nombre: 1 },
				{ code: 'releve_soldes_ambigus' }
			],
			nombre_alertes: 1
		};
		const { api, appels } = client(() => json(reponse, 201));
		const r = await importerDepot(api, CABINET, DOSSIER, A, B, {
			version: 1,
			corps: { solde_debut: '0', solde_fin: '-1500.5', confirmer: [3] }
		});
		assert.equal(r.import.lignes_ignorees, 1);
		assert.equal(r.avertissements[1]?.code, 'releve_soldes_ambigus');
		assert.deepEqual(appels[0]?.corps, { solde_debut: '0', solde_fin: '-1500.5', confirmer: [3] });
	});

	it('refus d’import : soldes incohérents (422) et fichier entièrement doublon (409 avec renvoi)', async () => {
		fixerLangue('fr');
		const e1 = await traduireReponse(json({ erreur: 'releve_soldes_incoherents' }, 422));
		assert.match(messageMetier(e1), /solde de début plus les mouvements/);
		const e2 = await traduireReponse(
			json(
				{ erreur: 'releve_deja_importe', imports: [A, 'pas-un-uuid'], lignes_deja_importees: 4 },
				409
			)
		);
		assert.equal(e2.statut, 409);
		assert.deepEqual(e2.detail?.imports, [A]);
		assert.equal(e2.detail?.lignesDejaImportees, 4);
	});

	it('lit les lignes page par page (curseur numérique) et garde le signe', async () => {
		const { api, appels } = client(() => json({ lignes: [LIGNE], suivant: 2 }));
		const p = await listerLignesReleve(api, CABINET, DOSSIER, B, 100);
		assert.equal(p.lignes[0]?.montant, '-1500.5');
		assert.equal(p.suivant, 2);
		assert.match(appels[0]?.chemin ?? '', /\/lignes\?limite=100&apres=100$/);
		assert.throws(() => listerLignesReleve(api, CABINET, DOSSIER, B, -1), TypeError);
		assert.ok(!estLigneReleve({ ...LIGNE, montant: -1500.5 }));
		assert.ok(!estLigneReleve({ ...LIGNE, statut: 'validee' }));
	});
});

describe('propositions et règles', () => {
	it('propose sans corps de lignes par défaut ; l’interface propose, le serveur écrit au brouillard', async () => {
		const { api, appels } = client(() =>
			json(
				{
					propositions: [
						{
							ligne_releve: A,
							ligne: 2,
							brouillon: B,
							nature: 'attente',
							regle: null,
							regle_version: null,
							compte: '4711',
							alertes: []
						}
					],
					ignorees: [{ ligne_releve: C, ligne: 3, code: 'montant_nul' }],
					avertissements: []
				},
				201
			)
		);
		const r = await proposerBrouillons(api, CABINET, DOSSIER, B);
		assert.equal(r.propositions[0]?.nature, 'attente');
		assert.deepEqual(appels[0]?.corps, {});
		assert.ok(appels[0]?.chemin.endsWith(`/imports/${B}/propositions`));
	});

	it('refus en bloc : les lignes ignorées sont conservées', async () => {
		const e = await traduireReponse(
			json(
				{
					erreur: 'releve_aucune_proposition',
					ignorees: [{ ligne_releve: A, ligne: 3, code: 'montant_nul' }]
				},
				409
			)
		);
		assert.deepEqual(e.detail?.ignorees, [{ ligne: 3, code: 'montant_nul' }]);
	});

	it('crée une règle avec ses critères', async () => {
		const corps = {
			nom: 'Frais bancaires',
			rang: 1,
			actif: true,
			regle: {
				sens: 'sortie',
				libelle: { mode: 'contient', valeur: 'FRAIS' },
				effet: { compte: '627' }
			}
		} as const;
		const { api, appels } = client(() =>
			json(
				{
					id: A,
					version: 1,
					rang: 1,
					actif: true,
					nom: corps.nom,
					regle: corps.regle,
					empreinte: EMPREINTE,
					cree_par: B,
					cree_le: INSTANT
				},
				201
			)
		);
		const r = await creerRegle(api, CABINET, DOSSIER, corps);
		assert.equal(r.version, 1);
		assert.deepEqual(appels[0]?.corps, corps);
	});
});

describe('messages des refus', () => {
	it('chaque motif des relevés est traduit sans rien citer, avec son statut', async () => {
		fixerLangue('fr');
		for (const [motif, statut] of MOTIFS_RELEVES) {
			const erreur = await traduireReponse(json({ erreur: motif }, statut));
			assert.equal(erreur.statut, statut);
			assert.equal(erreur.detail?.motif, motif);
			const message = messageMetier(erreur);
			assert.ok(message !== '' && !message.startsWith('erreur.') && !message.includes('{'), motif);
			assert.ok(chercher(`saisie.motif.${motif}`) !== null, motif);
		}
	});
});
