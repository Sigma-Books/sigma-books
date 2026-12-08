import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import { chercher, fixerLangue } from '../i18n/index.ts';
import { client, json } from './client-de-test.ts';
import { ErreurApi, traduireReponse } from './erreurs.ts';
import { messageMetier } from './messages.ts';
import {
	arreterCaisse,
	corpsArrete,
	creerCompteTresorerie,
	estCompteTresorerie,
	lireVirementsInternes,
	listerArretes,
	listerComptesTresorerie,
	modifierCompteTresorerie,
	MOTIFS_TRESORERIE
} from './tresorerie.ts';
import type { Uuid } from './types.ts';

const CABINET = '0b0f6c43-7c47-4a43-9d1e-2f4f6f0a1b2c' as Uuid;
const DOSSIER = '11111111-2222-4333-8444-555555555555' as Uuid;
const COMPTE = '22222222-2222-4222-8222-222222222222';
const AUTRE = '33333333-3333-4333-8333-333333333333';

const FICHE = {
	id: COMPTE,
	type: 'caisse',
	nom: 'Caisse principale',
	compte: { id: AUTRE, numero: '571-01' },
	journal: { id: DOSSIER, code: 'CA1' },
	devise: 'ZZD',
	plafond: '500000',
	compte_excedent: null,
	compte_manquant: { id: AUTRE, numero: '658' },
	archive: false,
	solde: '-1500.5',
	au: null,
	avertissements: [
		{ code: 'caisse_solde_crediteur', solde: '-1500.5' },
		{ code: 'caisse_plafond_depasse', solde: '600000', plafond: '500000' }
	]
};
const ARRETE = {
	id: AUTRE,
	compte_tresorerie: COMPTE,
	date: '2026-03-31',
	montant_compte: '1000',
	solde_comptable: '1200.5',
	ecart: '-200.5',
	piece: COMPTE,
	brouillon: null,
	arrete_par: AUTRE,
	arrete_le: '2026-03-31T17:00:00.000000Z'
};

describe('comptes de trésorerie', () => {
	it('liste les comptes avec solde signé et avertissements, la date en paramètre', async () => {
		const { api, appels } = client(() => json({ comptes: [FICHE] }));
		const comptes = await listerComptesTresorerie(api, CABINET, DOSSIER, '2026-03-31');
		assert.equal(comptes[0]?.solde, '-1500.5');
		assert.equal(comptes[0]?.avertissements.length, 2);
		assert.equal(
			appels[0]?.chemin,
			`/api/cabinets/${CABINET}/dossiers/${DOSSIER}/tresorerie/comptes?au=2026-03-31`
		);
		await assert.rejects(listerComptesTresorerie(api, CABINET, DOSSIER, '31/03/2026'), TypeError);
	});

	it('la garde refuse un montant flottant, un type inconnu ou un solde non canonique', () => {
		assert.ok(estCompteTresorerie(FICHE));
		assert.ok(!estCompteTresorerie({ ...FICHE, solde: 1500.5 }));
		assert.ok(!estCompteTresorerie({ ...FICHE, solde: '1500,5' }));
		assert.ok(!estCompteTresorerie({ ...FICHE, solde: '-0' }));
		assert.ok(!estCompteTresorerie({ ...FICHE, type: 'coffre' }));
		assert.ok(!estCompteTresorerie({ ...FICHE, avertissements: [{ code: '<b>' }] }));
	});

	it('crée un compte : le corps part tel quel, la réponse est la fiche', async () => {
		const { api, appels } = client(() => json(FICHE, 201));
		const corps = { type: 'caisse', nom: 'Caisse principale', plafond: '500000' } as const;
		const fiche = await creerCompteTresorerie(api, CABINET, DOSSIER, corps);
		assert.equal(fiche.id, COMPTE);
		assert.equal(appels[0]?.methode, 'POST');
		assert.deepEqual(appels[0]?.corps, corps);
	});

	it('modifie : un champ absent est inchangé, null efface', async () => {
		const { api, appels } = client(() => json(FICHE));
		await modifierCompteTresorerie(api, CABINET, DOSSIER, COMPTE, { plafond: null, archive: true });
		assert.ok(appels[0]?.chemin.endsWith(`/tresorerie/comptes/${COMPTE}/modification`));
		assert.deepEqual(appels[0]?.corps, { plafond: null, archive: true });
		assert.throws(() => modifierCompteTresorerie(api, CABINET, DOSSIER, '../x', {}), TypeError);
	});

	it('virements internes : solde et avertissements du serveur', async () => {
		const { api } = client(() =>
			json({
				au: null,
				comptes: [{ numero: '585', intitule: 'Transferts de fonds', solde: '12' }],
				avertissements: [{ code: 'virement_interne_non_solde', compte: '585', solde: '12' }]
			})
		);
		const v = await lireVirementsInternes(api, CABINET, DOSSIER);
		assert.equal(v.avertissements[0]?.code, 'virement_interne_non_solde');
	});
});

describe('arrêté de caisse', () => {
	it('envoie le comptage (date, montant, détail sans ligne vide) et rend les avertissements', async () => {
		const { api, appels } = client(() =>
			json({ ...ARRETE, avertissements: [{ code: 'compte_ecart_non_designe' }] }, 201)
		);
		const r = await arreterCaisse(
			api,
			CABINET,
			DOSSIER,
			COMPTE,
			corpsArrete('2026-03-31', '1000', ['  5 x 100  ', '', 'sac'])
		);
		assert.equal(r.ecart, '-200.5');
		assert.equal(r.avertissements[0]?.code, 'compte_ecart_non_designe');
		assert.deepEqual(appels[0]?.corps, {
			date: '2026-03-31',
			montant_compte: '1000',
			detail: ['5 x 100', 'sac']
		});
		assert.throws(() => corpsArrete('hier', '1', []), TypeError);
	});

	it('liste les arrêtés', async () => {
		const { api } = client(() => json({ arretes: [ARRETE] }));
		assert.equal((await listerArretes(api, CABINET, DOSSIER, COMPTE)).length, 1);
	});

	it('une réponse d’une autre forme devient reponse_invalide', async () => {
		const { api } = client(() => json({ comptes: 'x' }));
		await assert.rejects(
			listerComptesTresorerie(api, CABINET, DOSSIER),
			(e: unknown) => e instanceof ErreurApi && e.code === 'reponse_invalide'
		);
	});
});

describe('messages des refus', () => {
	it('chaque motif est traduit sans rien citer, avec son statut', async () => {
		fixerLangue('fr');
		for (const [motif, statut] of MOTIFS_TRESORERIE) {
			const erreur = await traduireReponse(json({ erreur: motif }, statut));
			assert.equal(erreur.statut, statut);
			assert.equal(erreur.detail?.motif, motif);
			const message = messageMetier(erreur);
			assert.ok(message !== '' && !message.startsWith('erreur.') && !message.includes('{'), motif);
			assert.ok(chercher(`saisie.motif.${motif}`) !== null, motif);
		}
	});
});

describe('refus de comptabiliser sur un compte de trésorerie archivé', () => {
	const ERREUR = new URL('../../../../crates/api/src/serveur/erreur.rs', import.meta.url);
	const CODE = 'validation_compte_tresorerie_archive';

	it('le code du serveur (422) est traduit sans rien citer', async () => {
		fixerLangue('fr');
		const erreur = await traduireReponse(json({ erreur: CODE }, 422));
		assert.equal(erreur.statut, 422);
		assert.equal(erreur.detail?.motif, CODE);
		const message = messageMetier(erreur);
		assert.ok(message !== '' && !message.startsWith('erreur.') && !message.includes('{'));
		assert.ok(chercher(`saisie.motif.${CODE}`) !== null);
	});

	// Sans les sources du serveur (dépôt partiel), le contrôle est sauté.
	it('le serveur rend ce code pour la validation', { skip: !existsSync(ERREUR) }, () => {
		const source = readFileSync(ERREUR, 'utf8');
		const debut = source.indexOf('impl MotifValidation {');
		assert.notEqual(debut, -1);
		assert.ok(source.slice(debut).includes(`=> "${CODE}"`));
	});
});
