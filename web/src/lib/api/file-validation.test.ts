import assert from 'node:assert/strict';
import { test } from 'node:test';
import { client, json } from './client-de-test.ts';
import {
	adresseImage,
	deciderDoublon,
	estDoublon,
	estPageFile,
	estPagesImages,
	estProposition,
	estResultatLotEleves,
	listerDoublons,
	listerFile,
	listerPages,
	validerLotEleves
} from './file-validation.ts';
import { ErreurApi } from './erreurs.ts';
import { lireUuid, type Uuid } from './types.ts';

const uuid = (texte: string): Uuid => {
	const v = lireUuid(texte);
	if (v === null) throw new Error('uuid de test invalide');
	return v;
};

const C = uuid('0b6f2f0e-8a3a-4a39-9d0c-3d6a8d6d3c11');
const D = uuid('1c7a3a1f-9b4b-4b4a-8e1d-4e7b9e7e4d22');
const P = uuid('2d8b4b20-ac5c-4c5b-9f2e-5f8cae8f5e33');
const B = uuid('3e9c5c31-bd6d-4d6c-8a3f-6a9dbf9a6f44');

const proposition = {
	brouillon: B,
	version: 2,
	journal: 'AC',
	date: '2026-03-15',
	libelle: 'Facture <img src=x onerror=alert(1)>',
	total_debit: '1000',
	a_revoir: false,
	niveau: 'eleve',
	raisons: ['regle_validee'],
	alertes: [],
	origine_imputation: 'regle',
	piece: P,
	etat_piece: 'proposee',
	tiers: null,
	doublons_en_attente: 0,
	eligible_lot: true,
	motifs_ineligibilite: []
};

test('garde de la proposition : champs fermés, codes de forme sûre', () => {
	assert.equal(estProposition(proposition), true);
	// Un libellé hostile reste du texte : la garde l'accepte, l'interface ne l'interprète jamais.
	assert.equal(typeof proposition.libelle, 'string');
	assert.equal(estProposition({ ...proposition, version: '2' }), false);
	assert.equal(estProposition({ ...proposition, brouillon: 'pas-un-uuid' }), false);
	assert.equal(estProposition({ ...proposition, raisons: ['<script>'] }), false);
	assert.equal(estProposition({ ...proposition, alertes: [1] }), false);
	assert.equal(estProposition({ ...proposition, piece: null, niveau: null }), true);
	assert.equal(estProposition({ ...proposition, eligible_lot: 1 }), false);
	const limites = { lot_eleves_max: 50 };
	assert.equal(
		estPageFile({ propositions: [proposition], limites, suivant: '2026-03-15_' + B }),
		true
	);
	assert.equal(estPageFile({ propositions: [proposition], limites, suivant: '../x' }), false);
	assert.equal(estPageFile({ propositions: [{}], limites }), false);
	// Le plafond vient de l'API : absent, hors de 1 à 100 ou mal typé, la page est refusée.
	assert.equal(estPageFile({ propositions: [proposition] }), false);
	for (const mauvais of [0, 101, -1, 1.5, '50', null]) {
		assert.equal(
			estPageFile({ propositions: [], limites: { lot_eleves_max: mauvais } }),
			false,
			String(mauvais)
		);
	}
	assert.equal(estPageFile({ propositions: [], limites: { lot_eleves_max: 100 } }), true);
	assert.equal(estPageFile({ propositions: [], limites: { lot_eleves_max: 1 } }), true);
});

test('garde des pages et des doublons', () => {
	assert.equal(
		estPagesImages({ pages: [{ page: 1, largeur: 800, hauteur: 1000, taille: 5 }] }),
		true
	);
	assert.equal(estPagesImages({ pages: [{ page: 0, largeur: 8, hauteur: 1, taille: 5 }] }), false);
	const d = {
		autre: D,
		couche: 2,
		motif: 'logique_probable',
		proposition: 'fusion',
		cree_le: '2026-03-15T10:00:00Z',
		decision: null
	};
	assert.equal(estDoublon(d), true);
	assert.equal(estDoublon({ ...d, couche: 5 }), false);
	assert.equal(estDoublon({ ...d, decision: { decision: 'lien' } }), false);
});

test('l’adresse de l’image est toujours une route de l’API, la page est bornée', () => {
	assert.equal(
		adresseImage(C, D, P, 3),
		`/api/cabinets/${C}/dossiers/${D}/pieces/${P}/image?page=3`
	);
	assert.equal(
		adresseImage(C, D, P, 0),
		`/api/cabinets/${C}/dossiers/${D}/pieces/${P}/image?page=1`
	);
	assert.equal(
		adresseImage(C, D, P, 1.5),
		`/api/cabinets/${C}/dossiers/${D}/pieces/${P}/image?page=1`
	);
	assert.ok(adresseImage(C, D, P, 2).startsWith('/api/'));
});

test('lecture de la file, des pages et des doublons : chemins et gardes', async () => {
	const { api, appels } = client((a) => {
		if (a.chemin.includes('/file-validation')) {
			return json({ propositions: [proposition], limites: { lot_eleves_max: 20 } });
		}
		if (a.chemin.endsWith('/pages')) {
			return json({ pages: [{ page: 1, largeur: 10, hauteur: 20, taille: 3 }] });
		}
		return json([]);
	});
	const premiere = await listerFile(api, C, D);
	assert.equal(premiere.propositions.length, 1);
	assert.equal(premiere.limites.lot_eleves_max, 20);
	await listerFile(api, C, D, `2026-03-15_${B}`);
	await listerFile(api, C, D, '../etc');
	assert.equal((await listerPages(api, C, D, P)).length, 1);
	assert.deepEqual(await listerDoublons(api, C, D, P), []);
	assert.deepEqual(
		appels.map((a) => a.chemin),
		[
			`/api/cabinets/${C}/dossiers/${D}/file-validation?limite=50`,
			`/api/cabinets/${C}/dossiers/${D}/file-validation?limite=50&apres=2026-03-15_${B}`,
			`/api/cabinets/${C}/dossiers/${D}/file-validation?limite=50`,
			`/api/cabinets/${C}/dossiers/${D}/pieces/${P}/pages`,
			`/api/cabinets/${C}/dossiers/${D}/pieces/${P}/doublons`
		]
	);
});

test('une réponse hors garde est refusée (reponse_invalide)', async () => {
	const { api } = client(() =>
		json({ propositions: [{ ...proposition, version: 'x' }], limites: { lot_eleves_max: 50 } })
	);
	await assert.rejects(
		() => listerFile(api, C, D),
		(e) => e instanceof ErreurApi && e.code === 'reponse_invalide'
	);
});

test('états d’erreur : 403, 404 et 409 sont des ErreurApi sans donnée', async () => {
	for (const statut of [403, 404, 409]) {
		const { api } = client(() => json({ erreur: 'x', libelle: 'secret' }, statut));
		await assert.rejects(
			() => listerPages(api, C, D, P),
			(e) => e instanceof ErreurApi && e.statut === statut && !String(e.message).includes('secret')
		);
	}
});

test('décision de doublon : la fusion cite la pièce conservée, les autres non', async () => {
	const { api, appels } = client(() =>
		json({ decision: 'fusion', piece_conservee: P, effet: 'brouillon_lie' })
	);
	await deciderDoublon(api, C, D, P, {
		autre: D,
		couche: 2,
		decision: 'fusion',
		conservee: P,
		motif: 'Même facture'
	});
	await deciderDoublon(api, C, D, P, {
		autre: D,
		couche: 2,
		decision: 'distinct',
		conservee: P,
		motif: 'Deux achats'
	});
	assert.deepEqual(appels[0].corps, {
		autre: D,
		couche: 2,
		decision: 'fusion',
		motif: 'Même facture',
		conservee: P
	});
	assert.equal('conservee' in (appels[1].corps as object), false);
	assert.equal(appels[0].chemin, `/api/cabinets/${C}/dossiers/${D}/pieces/${P}/doublons/decision`);
	assert.equal(appels[0].methode, 'POST');
});

test('lot des élevés : chemin, méthode, corps {brouillons:[{brouillon, version}]} et garde', async () => {
	const reponse = {
		elements: [
			{ brouillon: B, resultat: 'valide', numero: 'AC-2026-000001', rang: 1 },
			{ brouillon: P, resultat: 'deja_valide' }
		],
		valides: 1,
		deja_valides: 1
	};
	const { api, appels } = client(() => json(reponse));
	const r = await validerLotEleves(api, C, D, [
		{ brouillon: B, version: 3 },
		{ brouillon: P, version: 1 }
	]);
	assert.equal(appels[0].methode, 'POST');
	assert.equal(
		appels[0].chemin,
		`/api/cabinets/${C}/dossiers/${D}/file-validation/validation-par-lot`
	);
	assert.deepEqual(appels[0].corps, {
		brouillons: [
			{ brouillon: B, version: 3 },
			{ brouillon: P, version: 1 }
		]
	});
	assert.equal(r.valides, 1);
	assert.equal(r.elements[1].numero, null);
	assert.equal(estResultatLotEleves(reponse), true);
	assert.equal(estResultatLotEleves({ ...reponse, valides: '1' }), false);
	assert.equal(
		estResultatLotEleves({ ...reponse, elements: [{ brouillon: B, resultat: 'autre' }] }),
		false
	);
});
