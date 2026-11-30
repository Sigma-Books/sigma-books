import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { chercher, fixerLangue } from '../i18n/index.ts';
import { client, json } from './client-de-test.ts';
import {
	calculerEcheances,
	corpsRevision,
	creerCondition,
	estCalcul,
	estCondition,
	estEcheancesEcriture,
	estEcheancesTiers,
	lireEcheances,
	lireEcheancesTiers,
	listerConditions,
	modifierCondition,
	MOTIF_REVISION_CONCURRENTE,
	MOTIFS_ECHEANCIER,
	parametresEcheances,
	reviserEcheance
} from './echeancier.ts';
import { ErreurApi, traduireReponse } from './erreurs.ts';
import { messageMetier } from './messages.ts';
import type { Uuid } from './types.ts';

const CABINET = '0b0f6c43-7c47-4a43-9d1e-2f4f6f0a1b2c' as Uuid;
const DOSSIER = '11111111-2222-4333-8444-555555555555' as Uuid;
const CONDITION = '66666666-6666-4666-8666-666666666666';
const ECRITURE = '33333333-3333-4333-8333-333333333333';
const TIERS = '22222222-2222-4222-8222-222222222222';
const BASE = `/api/cabinets/${CABINET}/dossiers/${DOSSIER}`;

const COND = {
	id: CONDITION,
	code: '30C-60J',
	libelle: '30 % comptant, solde à 60 jours',
	actif: true,
	termes: [
		{ valeur: 'pourcentage', montant: '30', delai: 'jours', jours: 0 },
		{ valeur: 'solde', delai: 'jours', jours: 60 }
	]
};
const LIGNE = {
	position: 1,
	compte: '411000',
	tiers: TIERS,
	sens: 'debit',
	montant: '1500',
	echeance_initiale: '2026-04-01',
	echeance: '2026-04-15',
	residuel: '1500',
	statut: 'ouverte',
	situation: 'echue',
	retard_jours: 12,
	revisions: [
		{
			rang: 1,
			nouvelle_echeance: '2026-04-15',
			date_operation: '2026-03-30',
			motif: 'Accord du client',
			auteur: TIERS,
			cree_le: '2026-03-30T10:00:00Z'
		}
	]
};
/** Ligne de l'échéancier d'un tiers : son écriture, puis les champs de l'échéancier d'une écriture. */
const LIGNE_TIERS = {
	ecriture: ECRITURE,
	numero: 'VT-2026-000001',
	date_comptable: '2026-03-01',
	libelle: 'Facture de vente (exemple)',
	...LIGNE
};
const ECHEANCES_TIERS = { id: TIERS, au: '2026-04-27', lignes: [LIGNE_TIERS], suivant: '12-3' };
const ECHEANCES = { id: ECRITURE, date_comptable: '2026-03-01', au: '2026-04-27', lignes: [LIGNE] };

describe('gardes de l’échéancier', () => {
	it('une condition, un calcul et des échéances complets sont reconnus', () => {
		assert.equal(estCondition(COND), true);
		assert.equal(
			estCalcul({
				id: CONDITION,
				date: '2026-03-01',
				montant: '1000',
				termes: [{ date: '2026-03-01', montant: '300' }]
			}),
			true
		);
		assert.equal(estEcheancesEcriture(ECHEANCES), true);
		// Sans retard (non échue) : champ absent ou nul.
		const sansRetard: Record<string, unknown> = { ...LIGNE };
		delete sansRetard.retard_jours;
		assert.equal(
			estEcheancesEcriture({ ...ECHEANCES, lignes: [{ ...sansRetard, situation: 'a_echoir' }] }),
			true
		);
	});

	it('un terme, un statut ou un montant inattendu est refusé', () => {
		const terme = (t: Record<string, unknown>) => ({ ...COND, termes: [t] });
		assert.equal(estCondition(terme({ valeur: 'reste', delai: 'jours', jours: 1 })), false);
		assert.equal(estCondition(terme({ valeur: 'solde', delai: 'lundi', jours: 1 })), false);
		assert.equal(estCondition(terme({ valeur: 'solde', delai: 'jours', jours: 1.5 })), false);
		assert.equal(
			estCondition(terme({ valeur: 'fixe', montant: '1e3', delai: 'jours', jours: 1 })),
			false
		);
		const ligne = (l: Record<string, unknown>) => ({ ...ECHEANCES, lignes: [{ ...LIGNE, ...l }] });
		assert.equal(estEcheancesEcriture(ligne({ statut: 'payee' })), false);
		assert.equal(estEcheancesEcriture(ligne({ situation: 'bientot' })), false);
		assert.equal(estEcheancesEcriture(ligne({ residuel: '15.0' })), false);
		assert.equal(estEcheancesEcriture(ligne({ echeance: '2026-02-30' })), false);
	});
});

describe('échéancier d’un tiers', () => {
	it('une page complète est reconnue, la dernière page n’a pas de curseur', () => {
		assert.equal(estEcheancesTiers(ECHEANCES_TIERS), true);
		assert.equal(estEcheancesTiers({ ...ECHEANCES_TIERS, suivant: null, lignes: [] }), true);
		const sansCurseur: Record<string, unknown> = { ...ECHEANCES_TIERS };
		delete sansCurseur.suivant;
		assert.equal(estEcheancesTiers(sansCurseur), true);
		assert.equal((sansCurseur as { suivant: unknown }).suivant, null);
	});

	it('une ligne sans écriture, numéro, libellé ou aux champs inattendus est refusée', () => {
		const avec = (ligne: Record<string, unknown>) => ({
			...ECHEANCES_TIERS,
			lignes: [{ ...LIGNE_TIERS, ...ligne }]
		});
		assert.equal(estEcheancesTiers(avec({ ecriture: 'x' })), false);
		assert.equal(estEcheancesTiers(avec({ numero: 1 })), false);
		assert.equal(estEcheancesTiers(avec({ libelle: undefined })), false);
		assert.equal(estEcheancesTiers(avec({ date_comptable: '2026-02-30' })), false);
		assert.equal(estEcheancesTiers(avec({ statut: 'inconnu' })), false);
		assert.equal(estEcheancesTiers(avec({ residuel: '1E3' })), false);
		assert.equal(estEcheancesTiers({ ...ECHEANCES_TIERS, suivant: '../x' }), false);
		assert.equal(estEcheancesTiers({ ...ECHEANCES_TIERS, au: 'demain' }), false);
	});

	it('les paramètres sont vérifiés avant de former l’adresse', () => {
		assert.equal(parametresEcheances({}), '');
		assert.equal(parametresEcheances({ ouvertes: true }), '?ouvertes=true');
		assert.equal(parametresEcheances({ ouvertes: false }), '');
		assert.equal(
			parametresEcheances({ au: '2026-03-31', ouvertes: true, limite: 200, apres: '4-2' }),
			'?au=2026-03-31&ouvertes=true&limite=200&apres=4-2'
		);
		assert.throws(() => parametresEcheances({ limite: 0 }), TypeError);
		assert.throws(() => parametresEcheances({ limite: 1001 }), TypeError);
		assert.throws(() => parametresEcheances({ apres: '4-2&x=1' }), TypeError);
		assert.throws(() => parametresEcheances({ apres: '../..' }), TypeError);
		assert.throws(() => parametresEcheances({ au: '2026-13-01' }), TypeError);
	});

	it('lit les échéances d’un tiers par la route du tiers, jamais écriture par écriture', async () => {
		const lecture = client(() => json(ECHEANCES_TIERS));
		const page = await lireEcheancesTiers(lecture.api, CABINET, DOSSIER, TIERS, {
			ouvertes: true,
			limite: 200
		});
		assert.equal(page.lignes[0]?.libelle, 'Facture de vente (exemple)');
		await lireEcheancesTiers(lecture.api, CABINET, DOSSIER, TIERS, { apres: '12-3' });
		assert.deepEqual(
			lecture.appels.map((a) => [a.methode, a.chemin]),
			[
				['GET', `${BASE}/echeances/tiers/${TIERS}?ouvertes=true&limite=200`],
				['GET', `${BASE}/echeances/tiers/${TIERS}?apres=12-3`]
			]
		);
		assert.throws(() => lireEcheancesTiers(lecture.api, CABINET, DOSSIER, '../x'), TypeError);
	});
});

describe('appels', () => {
	it('liste, crée et modifie les conditions par les bons chemins', async () => {
		const lecture = client(() => json({ conditions: [COND] }));
		const liste = await listerConditions(lecture.api, CABINET, DOSSIER);
		assert.equal(liste.length, 1);
		assert.deepEqual(lecture.appels[0], {
			methode: 'GET',
			chemin: `${BASE}/conditions-reglement`,
			corps: undefined
		});

		const ecriture = client(() => json(COND, 201));
		const corps = { code: '30C-60J', libelle: 'x', termes: COND.termes } as Parameters<
			typeof creerCondition
		>[3];
		await creerCondition(ecriture.api, CABINET, DOSSIER, corps);
		assert.deepEqual(ecriture.appels[0], {
			methode: 'POST',
			chemin: `${BASE}/conditions-reglement`,
			corps
		});

		const modification = client(() => json(COND));
		await modifierCondition(modification.api, CABINET, DOSSIER, CONDITION, { actif: false });
		assert.deepEqual(modification.appels[0], {
			methode: 'POST',
			chemin: `${BASE}/conditions-reglement/${CONDITION}/modification`,
			corps: { actif: false }
		});
	});

	it('l’assistant demande le calcul au serveur avec date et montant vérifiés', async () => {
		const { api, appels } = client(() =>
			json({
				id: CONDITION,
				date: '2026-03-01',
				montant: '1000.5',
				termes: [{ date: '2026-03-01', montant: '1000.5' }]
			})
		);
		await calculerEcheances(api, CABINET, DOSSIER, CONDITION, '2026-03-01', '1000.5');
		assert.equal(
			appels[0]?.chemin,
			`${BASE}/conditions-reglement/${CONDITION}/echeances?date=2026-03-01&montant=1000.5`
		);
		assert.throws(
			() => calculerEcheances(api, CABINET, DOSSIER, CONDITION, '2026-03-01&x=1', '10'),
			TypeError
		);
		assert.throws(
			() => calculerEcheances(api, CABINET, DOSSIER, CONDITION, '2026-03-01', '10,5'),
			TypeError
		);
		assert.throws(
			() => calculerEcheances(api, CABINET, DOSSIER, '../x', '2026-03-01', '10'),
			TypeError
		);
	});

	it('lit les échéances d’une écriture et révise avec motif', async () => {
		const lecture = client(() => json(ECHEANCES));
		await lireEcheances(lecture.api, CABINET, DOSSIER, ECRITURE);
		await lireEcheances(lecture.api, CABINET, DOSSIER, ECRITURE, '2026-05-01');
		assert.deepEqual(
			lecture.appels.map((a) => a.chemin),
			[`${BASE}/echeances/${ECRITURE}`, `${BASE}/echeances/${ECRITURE}?au=2026-05-01`]
		);
		assert.throws(
			() => lireEcheances(lecture.api, CABINET, DOSSIER, ECRITURE, 'demain'),
			TypeError
		);

		const revision = client(() => json(ECHEANCES, 201));
		await reviserEcheance(
			revision.api,
			CABINET,
			DOSSIER,
			ECRITURE,
			corpsRevision(1, '2026-05-15', ' Accord du client ')
		);
		assert.deepEqual(revision.appels[0], {
			methode: 'POST',
			chemin: `${BASE}/echeances/${ECRITURE}/revisions`,
			corps: { position: 1, nouvelle_echeance: '2026-05-15', motif: 'Accord du client' }
		});
	});

	it('une réponse d’une autre forme devient reponse_invalide', async () => {
		const { api } = client(() => json({ conditions: [{ id: 'x' }] }));
		await assert.rejects(
			listerConditions(api, CABINET, DOSSIER),
			(e: unknown) => e instanceof ErreurApi && e.code === 'reponse_invalide'
		);
	});
});

describe('messages des refus', () => {
	it('chaque motif du serveur est traduit sans rien citer, avec son statut', async () => {
		fixerLangue('fr');
		for (const [motif, statut] of MOTIFS_ECHEANCIER) {
			const erreur = await traduireReponse(json({ erreur: motif }, statut));
			assert.equal(erreur.detail?.motif, motif);
			const message = messageMetier(erreur);
			assert.ok(message !== '' && !message.startsWith('erreur.') && !message.includes('{'), motif);
			assert.ok(chercher(`saisie.motif.${motif}`) !== null, motif);
		}
	});

	it('la révision concurrente est un 409 distinct de la ligne soldée', async () => {
		fixerLangue('fr');
		const concurrente = await traduireReponse(json({ erreur: MOTIF_REVISION_CONCURRENTE }, 409));
		const soldee = await traduireReponse(json({ erreur: 'echeance_soldee' }, 409));
		assert.equal(concurrente.detail?.motif, 'echeance_revision_concurrente');
		assert.notEqual(messageMetier(concurrente), messageMetier(soldee));
		assert.match(messageMetier(concurrente), /relues/);
	});
});
