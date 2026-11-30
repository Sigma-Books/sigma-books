import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { client, json } from './client-de-test.ts';
import { ErreurApi } from './erreurs.ts';
import { listerComptes, listerTiersBorne, PAGES_TIERS_MAX } from './referentiel.ts';
import type { Uuid } from './types.ts';

const CABINET = '0b0f6c43-7c47-4a43-9d1e-2f4f6f0a1b2c' as Uuid;
const DOSSIER = '11111111-2222-4333-8444-555555555555' as Uuid;
const ID = '22222222-2222-4222-8222-222222222222';

// Comptes inventés : le serveur dit lui-même lesquels sont lettrables et quels types de tiers un
// compte collectif admet (l'interface ne connaît aucun numéro).
const COMPTE = {
	id: ID,
	numero: '4011',
	intitule: 'Compte collectif (exemple)',
	actif: true,
	mouvement: true,
	collectif: true,
	lettrable: true,
	types_tiers: ['fournisseur']
};

describe('lecture des comptes', () => {
	it('chaque compte dit s’il est lettrable et les types de tiers admis', async () => {
		const sansTiers = { ...COMPTE, id: '33333333-3333-4333-8333-333333333333', collectif: false };
		const { api, appels } = client(() =>
			json({
				comptes: [COMPTE, { ...sansTiers, lettrable: false, types_tiers: [] }]
			})
		);
		const comptes = await listerComptes(api, CABINET, DOSSIER);
		assert.equal(appels[0]?.chemin, `/api/cabinets/${CABINET}/dossiers/${DOSSIER}/comptes`);
		assert.equal(comptes[0]?.lettrable, true);
		assert.deepEqual(comptes[0]?.types_tiers, ['fournisseur']);
		assert.equal(comptes[1]?.lettrable, false);
		assert.deepEqual(comptes[1]?.types_tiers, []);
	});

	it('un compte sans ces champs, ou aux champs mal formés, est refusé', async () => {
		const sans = (champ: string) => {
			const c: Record<string, unknown> = { ...COMPTE };
			delete c[champ];
			return c;
		};
		for (const compte of [
			sans('lettrable'),
			sans('types_tiers'),
			{ ...COMPTE, lettrable: 'oui' },
			{ ...COMPTE, types_tiers: 'client' },
			{ ...COMPTE, types_tiers: [1] },
			{ ...COMPTE, types_tiers: ['Pas Valide'] }
		]) {
			const { api } = client(() => json({ comptes: [compte] }));
			await assert.rejects(
				listerComptes(api, CABINET, DOSSIER),
				(e: unknown) => e instanceof ErreurApi && e.code === 'reponse_invalide',
				JSON.stringify(compte)
			);
		}
	});
});

describe('lecture des tiers', () => {
	const page = (suite: string | null) =>
		json({ tiers: [{ id: ID, nom: 'Client', actif: true }], suite });

	it('liste complète : pas de signal de troncature', async () => {
		const { api, appels } = client(({ chemin }) => page(chemin.includes('apres=') ? null : 'abc'));
		const r = await listerTiersBorne(api, CABINET, DOSSIER);
		assert.equal(r.tronquee, false);
		assert.equal(r.tiers.length, 2);
		assert.equal(appels.length, 2);
	});

	it('au-delà du plafond de pages : la liste est signalée tronquée', async () => {
		const { api, appels } = client(() => page('abc'));
		const r = await listerTiersBorne(api, CABINET, DOSSIER);
		assert.equal(r.tronquee, true);
		assert.equal(appels.length, PAGES_TIERS_MAX);
	});
});
