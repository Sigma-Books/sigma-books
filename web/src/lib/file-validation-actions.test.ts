import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { ClientApi } from './api/client.ts';
import { client, json } from './api/client-de-test.ts';
import { lireUuid, type Uuid } from './api/types.ts';
import {
	decisionDoublon,
	motifApres,
	proposerRechargement,
	validerEcriture,
	type Verrou
} from './file-validation-actions.ts';

const uuid = (n: number): Uuid => {
	const v = lireUuid(`00000000-0000-4000-8000-${String(n).padStart(12, '0')}`);
	if (v === null) throw new Error('uuid');
	return v;
};
const [C, D, P, B, AUTRE] = [uuid(1), uuid(2), uuid(3), uuid(4), uuid(5)];

const validation = {
	id: B,
	numero: 'AC-2026-000001',
	rang: 1,
	empreinte: 'e',
	format: 1,
	date_validation: '2026-03-15',
	origine: 'validation',
	origine_numero: 'AC-2026-000001'
};
const decision = { autre: AUTRE, couche: 2, decision: 'distinct' as const, motif: 'Deux achats' };

test('la validation envoie la version de l’écriture affichée', async () => {
	const { api, appels } = client(() => json(validation));
	const issue = await validerEcriture(api, C, D, { id: B, version: 7 }, { pris: false });
	assert.equal(issue.statut, 'fait');
	assert.deepEqual(appels[0].corps, { version: 7 });
	assert.equal(appels[0].chemin, `/api/cabinets/${C}/dossiers/${D}/brouillard/${B}/validation`);
});

test('double envoi : le second est ignoré tant que le premier est en cours, puis permis', async () => {
	let liberer: () => void = () => {};
	const attente = new Promise<void>((r) => (liberer = r));
	const { api, appels } = client(() => json(validation));
	const verrou: Verrou = { pris: false };
	// Le faux serveur répond après `attente` : on garde le premier envoi en vol.
	const lent = {
		...api,
		muter: (async (methode, chemin, garde, corps) => {
			await attente;
			return api.muter(methode, chemin, garde, corps);
		}) as ClientApi['muter']
	} satisfies ClientApi;
	const premier = validerEcriture(lent, C, D, { id: B, version: 1 }, verrou);
	const second = await validerEcriture(lent, C, D, { id: B, version: 1 }, verrou);
	assert.equal(second.statut, 'ignoree');
	liberer();
	assert.equal((await premier).statut, 'fait');
	assert.equal(verrou.pris, false);
	assert.equal(appels.length, 1);
	const encore = await validerEcriture(api, C, D, { id: B, version: 1 }, verrou);
	assert.equal(encore.statut, 'fait');
});

test('refus 403, 404 et 409 de la validation : rendus, verrou relâché', async () => {
	for (const statut of [403, 404, 409]) {
		const { api } = client(() =>
			json({ erreur: statut === 409 ? 'brouillon_perime' : 'x', libelle: 'secret' }, statut)
		);
		const verrou: Verrou = { pris: false };
		const issue = await validerEcriture(api, C, D, { id: B, version: 1 }, verrou);
		assert.equal(issue.statut, 'refusee');
		if (issue.statut !== 'refusee') return;
		assert.equal(issue.erreur.statut, statut);
		assert.equal(String(issue.erreur.message).includes('secret'), false);
		assert.equal(verrou.pris, false);
	}
});

test('une réponse hors garde est un refus « reponse_invalide », jamais une validation', async () => {
	const { api } = client(() => json({ pas: 'une validation' }));
	const issue = await validerEcriture(api, C, D, { id: B, version: 1 }, { pris: false });
	assert.equal(issue.statut, 'refusee');
	assert.equal(issue.statut === 'refusee' && issue.erreur.code, 'reponse_invalide');
});

test('409 brouillon_perime : le rechargement est proposé, pas pour les autres 409', async () => {
	const { api } = client(() => json({ erreur: 'brouillon_perime' }, 409));
	const perime = await validerEcriture(api, C, D, { id: B, version: 1 }, { pris: false });
	assert.equal(perime.statut === 'refusee' && proposerRechargement(perime.erreur), true);
	const { api: api2 } = client(() => json({ erreur: 'doublon_deja_decide' }, 409));
	const autre = await decisionDoublon(api2, C, D, P, decision, { pris: false });
	assert.equal(autre.statut === 'refusee' && proposerRechargement(autre.erreur), false);
	assert.equal(autre.statut === 'refusee' && autre.erreur.detail?.motif, 'doublon_deja_decide');
});

test('décision de doublon : 403, 404 et 409 rendus, sans perte du motif saisi', async () => {
	for (const statut of [403, 404, 409]) {
		const { api } = client(() => json({ erreur: 'x' }, statut));
		const issue = await decisionDoublon(api, C, D, P, decision, { pris: false });
		assert.equal(issue.statut, 'refusee');
		assert.equal(motifApres(issue, 'Mon motif'), 'Mon motif');
	}
	const { api } = client(() =>
		json({ decision: 'distinct', piece_conservee: null, effet: 'aucun' })
	);
	const fait = await decisionDoublon(api, C, D, P, decision, { pris: false });
	assert.equal(fait.statut, 'fait');
	assert.equal(motifApres(fait, 'Mon motif'), '');
	assert.equal(motifApres({ statut: 'ignoree' }, 'Mon motif'), 'Mon motif');
});

test('décision de doublon : un seul envoi à la fois', async () => {
	const { api, appels } = client(() =>
		json({ decision: 'distinct', piece_conservee: null, effet: 'aucun' })
	);
	const verrou: Verrou = { pris: false };
	const [a, b] = await Promise.all([
		decisionDoublon(api, C, D, P, decision, verrou),
		decisionDoublon(api, C, D, P, decision, verrou)
	]);
	assert.deepEqual([a.statut, b.statut].sort(), ['fait', 'ignoree']);
	assert.equal(appels.length, 1);
});
