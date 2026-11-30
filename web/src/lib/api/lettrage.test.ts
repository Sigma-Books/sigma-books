import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { chercher, fixerLangue } from '../i18n/index.ts';
import { client, json } from './client-de-test.ts';
import { ErreurApi, traduireReponse } from './erreurs.ts';
import {
	AVERTISSEMENT_NON_ROMPABLE,
	corpsLettrage,
	corpsRupture,
	estLectureLettrage,
	estLettrageCree,
	estLigneLue,
	estMontantCanonique,
	estRuptureCreee,
	lettrer,
	lireLettrageCompte,
	lireLettrageTiers,
	MOTIF_EXERCICE_CLOS,
	MOTIFS_LETTRAGE,
	parametresPage,
	rompre
} from './lettrage.ts';
import { messageMetier } from './messages.ts';
import type { Uuid } from './types.ts';

const CABINET = '0b0f6c43-7c47-4a43-9d1e-2f4f6f0a1b2c' as Uuid;
const DOSSIER = '11111111-2222-4333-8444-555555555555' as Uuid;
const TIERS = '22222222-2222-4222-8222-222222222222';
const ECRITURE = '33333333-3333-4333-8333-333333333333' as Uuid;
const AUTRE = '44444444-4444-4444-8444-444444444444' as Uuid;
const LETTRAGE = '55555555-5555-4555-8555-555555555555';

const LIGNE = {
	ecriture: ECRITURE,
	numero: 'VT-2026-000001',
	position: 1,
	date: '2026-03-01',
	sens: 'debit',
	montant: '1500.5',
	residuel: '1500.5',
	lettres: [],
	tiers: TIERS
};
/** Ligne d'une lecture : la ligne plus le libellé de l'écriture et l'échéance effective. */
const LIGNE_LUE = { ...LIGNE, libelle: 'Facture de vente (exemple)', echeance: '2026-04-30' };
const COMPTE = { id: DOSSIER, numero: '411000' };
const LIEN = {
	debit: { ecriture: ECRITURE, position: 1 },
	credit: { ecriture: AUTRE, position: 2 },
	montant: '1000'
};
const LETTRAGE_LU = {
	id: LETTRAGE,
	lettre: 'A',
	date: '2026-03-02',
	origine: 'manuelle',
	auteur: TIERS,
	total: false,
	date_effet: '2026-03-01',
	rupture: null,
	liens: [LIEN]
};
const LECTURE = {
	id: TIERS,
	comptes: [{ compte: COMPTE, lignes: [LIGNE_LUE], lettrages: [LETTRAGE_LU] }],
	suivant: '12-3'
};

describe('gardes du lettrage', () => {
	it('une lecture complète est reconnue', () => {
		assert.equal(estLectureLettrage(LECTURE), true);
		assert.equal(estLectureLettrage({ ...LECTURE, suivant: null }), true);
		assert.equal(estLectureLettrage({ ...LECTURE, suivant: undefined }), true);
	});

	it('un montant non canonique, un sens ou un curseur inattendu est refusé', () => {
		const avec = (ligne: Record<string, unknown>) => ({
			...LECTURE,
			comptes: [{ compte: COMPTE, lignes: [{ ...LIGNE_LUE, ...ligne }], lettrages: [] }]
		});
		assert.equal(estLectureLettrage(avec({ residuel: '1E3' })), false);
		assert.equal(estLectureLettrage(avec({ residuel: '1500.50' })), false);
		assert.equal(estLectureLettrage(avec({ montant: '-5' })), false);
		assert.equal(estLectureLettrage(avec({ montant: 1500 })), false);
		assert.equal(estLectureLettrage(avec({ sens: 'dr' })), false);
		assert.equal(estLectureLettrage(avec({ position: 0 })), false);
		assert.equal(estLectureLettrage({ ...LECTURE, suivant: '../x' }), false);
	});

	it('une ligne lue porte libellé et échéance ; sans tiers, l’échéance est nulle', () => {
		const avec = (ligne: Record<string, unknown>) => ({
			...LECTURE,
			comptes: [{ compte: COMPTE, lignes: [{ ...LIGNE_LUE, ...ligne }], lettrages: [] }]
		});
		assert.equal(estLectureLettrage(avec({ echeance: null, tiers: null })), true);
		assert.equal(estLectureLettrage(avec({ libelle: '' })), true);
		const sans = { ...LIGNE_LUE } as Record<string, unknown>;
		delete sans.libelle;
		assert.equal(
			estLectureLettrage({
				...LECTURE,
				comptes: [{ compte: COMPTE, lignes: [sans], lettrages: [] }]
			}),
			false
		);
		assert.equal(estLectureLettrage(avec({ libelle: 12 })), false);
		assert.equal(estLectureLettrage(avec({ echeance: '2026-13-45' })), false);
		assert.equal(estLectureLettrage(avec({ echeance: undefined })), false);
		// Les lignes d'un lettrage et d'une rupture n'ont ni libellé ni échéance (réponses inchangées).
		assert.equal(estLigneLue(LIGNE), false);
		assert.equal(estLigneLue(LIGNE_LUE), true);
	});

	it('montants : forme canonique stricte, zéro admis', () => {
		assert.equal(estMontantCanonique('0'), true);
		assert.equal(estMontantCanonique('12.5'), true);
		assert.equal(estMontantCanonique('012'), false);
		assert.equal(estMontantCanonique('12.'), false);
		assert.equal(estMontantCanonique(12), false);
	});

	it('une rupture rendue par le serveur est reconnue, motif compris', () => {
		const rompu = {
			...LETTRAGE_LU,
			rupture: { id: LETTRAGE, date: '2026-03-05', auteur: TIERS, motif: 'Erreur de tiers' }
		};
		assert.equal(
			estLectureLettrage({
				...LECTURE,
				comptes: [{ compte: COMPTE, lignes: [], lettrages: [rompu] }]
			}),
			true
		);
		assert.equal(
			estLectureLettrage({
				...LECTURE,
				comptes: [{ compte: COMPTE, lignes: [], lettrages: [{ ...rompu, origine: 'x' }] }]
			}),
			false
		);
	});

	it('la réponse d’un lettrage et celle d’une rupture portent leurs avertissements et lignes', () => {
		const cree = {
			id: LETTRAGE,
			compte: COMPTE,
			lettre: 'A',
			date: '2026-03-02',
			origine: 'manuelle',
			total: true,
			liens: [LIEN],
			lignes: [{ ...LIGNE, residuel: '0' }],
			avertissements: [AVERTISSEMENT_NON_ROMPABLE]
		};
		assert.equal(estLettrageCree(cree), true);
		assert.equal(estLettrageCree({ ...cree, avertissements: ['Pas un code!'] }), false);
		const rupture = {
			id: LETTRAGE,
			lettrage: LETTRAGE,
			compte: COMPTE,
			lettre: 'A',
			date: '2026-03-05',
			lignes: [LIGNE]
		};
		assert.equal(estRuptureCreee(rupture), true);
		assert.equal(estRuptureCreee({ ...rupture, lettrage: 'x' }), false);
	});
});

describe('corps et adresses', () => {
	it('le corps du lettrage ne porte que écriture et position', () => {
		assert.deepEqual(
			corpsLettrage([
				{ ecriture: ECRITURE, position: 1 },
				{ ecriture: AUTRE, position: 2 }
			]),
			{
				lignes: [
					{ ecriture: ECRITURE, position: 1 },
					{ ecriture: AUTRE, position: 2 }
				]
			}
		);
		assert.deepEqual(corpsRupture('  Mauvais tiers  '), { motif: 'Mauvais tiers' });
	});

	it('la pagination n’accepte que le curseur du serveur', () => {
		assert.equal(parametresPage({}), '');
		assert.equal(parametresPage({ limite: 200 }), '?limite=200');
		assert.equal(parametresPage({ limite: 200, apres: '12-3' }), '?limite=200&apres=12-3');
		assert.throws(() => parametresPage({ apres: '12-3&x=1' }), TypeError);
		assert.throws(() => parametresPage({ apres: '../..' }), TypeError);
		assert.throws(() => parametresPage({ limite: 0 }), TypeError);
	});

	it('les lignes ouvertes se demandent au serveur, le défaut garde le contrat d’avant', () => {
		assert.equal(parametresPage({ ouvertes: true }), '?ouvertes=true');
		assert.equal(
			parametresPage({ limite: 200, ouvertes: true, apres: '12-3' }),
			'?limite=200&apres=12-3&ouvertes=true'
		);
		assert.equal(parametresPage({ ouvertes: false }), '');
	});

	it('lit un tiers, un compte, lettre et rompt par les bons chemins', async () => {
		const lecture = client(() => json(LECTURE));
		await lireLettrageTiers(lecture.api, CABINET, DOSSIER, TIERS, { limite: 200 });
		await lireLettrageCompte(lecture.api, CABINET, DOSSIER, DOSSIER, { apres: '12-3' });
		await lireLettrageTiers(lecture.api, CABINET, DOSSIER, TIERS, { ouvertes: true });
		const base = `/api/cabinets/${CABINET}/dossiers/${DOSSIER}/lettrage`;
		assert.deepEqual(
			lecture.appels.map((a) => [a.methode, a.chemin]),
			[
				['GET', `${base}/tiers/${TIERS}?limite=200`],
				['GET', `${base}/comptes/${DOSSIER}?apres=12-3`],
				['GET', `${base}/tiers/${TIERS}?ouvertes=true`]
			]
		);

		const cree = client(() =>
			json(
				{
					id: LETTRAGE,
					compte: COMPTE,
					lettre: 'A',
					date: '2026-03-02',
					origine: 'manuelle',
					total: false,
					liens: [LIEN],
					lignes: [LIGNE],
					avertissements: []
				},
				201
			)
		);
		await lettrer(cree.api, CABINET, DOSSIER, [{ ecriture: ECRITURE, position: 1 }]);
		assert.deepEqual(cree.appels[0], {
			methode: 'POST',
			chemin: `${base}/lettrages`,
			corps: { lignes: [{ ecriture: ECRITURE, position: 1 }] }
		});

		const rompu = client(() =>
			json(
				{
					id: LETTRAGE,
					lettrage: LETTRAGE,
					compte: COMPTE,
					lettre: 'A',
					date: '2026-03-05',
					lignes: [LIGNE]
				},
				201
			)
		);
		await rompre(rompu.api, CABINET, DOSSIER, LETTRAGE, 'Erreur');
		assert.deepEqual(rompu.appels[0], {
			methode: 'POST',
			chemin: `${base}/lettrages/${LETTRAGE}/rupture`,
			corps: { motif: 'Erreur' }
		});
	});

	it('un identifiant mal formé ne forme jamais d’adresse', () => {
		const { api } = client(() => json(LECTURE));
		assert.throws(() => lireLettrageTiers(api, CABINET, DOSSIER, '../x'), TypeError);
		assert.throws(() => rompre(api, CABINET, DOSSIER, 'x/y', 'm'), TypeError);
	});

	it('une réponse d’une autre forme devient reponse_invalide', async () => {
		const { api } = client(() => json({ id: TIERS, comptes: 'x', suivant: null }));
		await assert.rejects(
			lireLettrageTiers(api, CABINET, DOSSIER, TIERS),
			(e: unknown) => e instanceof ErreurApi && e.code === 'reponse_invalide'
		);
	});
});

describe('messages des refus', () => {
	it('chaque motif du serveur est traduit sans rien citer, avec son statut', async () => {
		fixerLangue('fr');
		for (const [motif, statut] of MOTIFS_LETTRAGE) {
			const erreur = await traduireReponse(json({ erreur: motif }, statut));
			assert.equal(erreur.statut, statut);
			assert.equal(erreur.detail?.motif, motif);
			const message = messageMetier(erreur);
			assert.ok(message !== '' && !message.startsWith('erreur.') && !message.includes('{'), motif);
			assert.ok(chercher(`saisie.motif.${motif}`) !== null, motif);
		}
	});

	it('le refus après clôture est un 409 expliqué, l’avertissement a son message', async () => {
		fixerLangue('fr');
		const erreur = await traduireReponse(json({ erreur: MOTIF_EXERCICE_CLOS }, 409));
		assert.equal(erreur.statut, 409);
		assert.match(messageMetier(erreur), /exercice clos/);
		assert.match(
			chercher(`lettrage.avertissement.${AVERTISSEMENT_NON_ROMPABLE}`) ?? '',
			/exercice/
		);
		assert.notEqual(chercher('lettrage.avertissement.inconnu'), null);
	});
});
