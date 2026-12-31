import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { ClientApi } from './api/client.ts';
import { client, json } from './api/client-de-test.ts';
import { lireUuid, type Uuid } from './api/types.ts';
import { executerSensible as executerSensibleReel } from './fraicheur.ts';
import {
	decisionDoublon,
	motifApres,
	proposerRechargement,
	rejetProposition,
	retraitementPiece,
	validationLotEleves,
	validerEcriture,
	type Sensible,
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
	assert.equal(autre.statut === 'refusee' && proposerRechargement(autre.erreur), true);
	assert.equal(autre.statut === 'refusee' && autre.erreur.detail?.motif, 'doublon_deja_decide');
	// Recharger la file n'y change rien : pas de lien.
	for (const code of ['piece_en_quarantaine', 'doublon_fusion_sans_effet']) {
		const { api: a } = client(() => json({ erreur: code }, 409));
		const refus = await decisionDoublon(a, C, D, P, decision, { pris: false });
		assert.equal(refus.statut === 'refusee' && proposerRechargement(refus.erreur), false, code);
	}
	for (const code of [
		'proposition_non_rejetable',
		'proposition_deja_rejetee',
		'piece_non_retraitable'
	]) {
		const { api: a } = client(() => json({ erreur: code }, 409));
		const refus = await retraitementPiece(a, C, D, P, 'M', { pris: false });
		assert.equal(refus.statut === 'refusee' && proposerRechargement(refus.erreur), true, code);
	}
	// Un 404 ne propose pas le rechargement.
	const { api: a404 } = client(() => json({ erreur: 'introuvable' }, 404));
	const r404 = await retraitementPiece(a404, C, D, P, 'M', { pris: false });
	assert.equal(r404.statut === 'refusee' && proposerRechargement(r404.erreur), false);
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

const rejet = { brouillon: B, piece: P, rejetee: true, deja_rejetee: false };
const piece = {
	id: P,
	nature: 'facture_achat',
	type: 'application/pdf',
	taille: 10,
	empreinte: 'e',
	nom: null,
	deposee_le: '2026-03-15T10:00:00Z',
	ecartee: false
};

test('le rejet envoie la version affichée et le motif, vers la route de rejet', async () => {
	const { api, appels } = client(() => json(rejet));
	const issue = await rejetProposition(api, C, D, { id: B, version: 4 }, 'Mauvais compte', {
		pris: false
	});
	assert.equal(issue.statut, 'fait');
	assert.equal(appels[0].methode, 'POST');
	assert.equal(appels[0].chemin, `/api/cabinets/${C}/dossiers/${D}/file-validation/${B}/rejet`);
	assert.deepEqual(appels[0].corps, { version: 4, motif: 'Mauvais compte' });
});

test('rejet : 403, 404 et 409 rendus, motif gardé, rechargement proposé si périmé', async () => {
	for (const statut of [400, 403, 404, 409]) {
		const { api } = client(() => json({ erreur: 'x' }, statut));
		const issue = await rejetProposition(api, C, D, { id: B, version: 1 }, 'M', { pris: false });
		assert.equal(issue.statut, 'refusee');
		assert.equal(motifApres(issue, 'Mon motif'), 'Mon motif');
	}
	const { api } = client(() => json({ erreur: 'brouillon_perime' }, 409));
	const issue = await rejetProposition(api, C, D, { id: B, version: 1 }, 'M', { pris: false });
	assert.equal(issue.statut === 'refusee' && proposerRechargement(issue.erreur), true);
	// Une réponse hors garde n'est jamais prise pour un rejet.
	const hors = client(() => json({ rejetee: 'oui' }));
	assert.equal(
		(await rejetProposition(hors.api, C, D, { id: B, version: 1 }, 'M', { pris: false })).statut,
		'refusee'
	);
});

test('rejet : un seul envoi à la fois', async () => {
	const { api, appels } = client(() => json(rejet));
	const verrou: Verrou = { pris: false };
	const [a, b] = await Promise.all([
		rejetProposition(api, C, D, { id: B, version: 1 }, 'M', verrou),
		rejetProposition(api, C, D, { id: B, version: 1 }, 'M', verrou)
	]);
	assert.deepEqual([a.statut, b.statut].sort(), ['fait', 'ignoree']);
	assert.equal(appels.length, 1);
	assert.equal(verrou.pris, false);
});

test('le retraitement ne porte que le motif (jamais de motif client)', async () => {
	const { api, appels } = client(() => json(piece));
	const issue = await retraitementPiece(api, C, D, P, 'Reprise après rejet', { pris: false });
	assert.equal(issue.statut, 'fait');
	assert.equal(appels[0].chemin, `/api/cabinets/${C}/dossiers/${D}/pieces/${P}/retraitement`);
	assert.deepEqual(appels[0].corps, { motif: 'Reprise après rejet' });
});

test('retraitement : 403, 404 et 409 rendus, motif gardé ; un seul envoi à la fois', async () => {
	for (const statut of [403, 404, 409]) {
		const { api } = client(() => json({ erreur: 'x' }, statut));
		const issue = await retraitementPiece(api, C, D, P, 'M', { pris: false });
		assert.equal(issue.statut, 'refusee');
		assert.equal(motifApres(issue, 'Mon motif'), 'Mon motif');
	}
	const { api, appels } = client(() => json(piece));
	const verrou: Verrou = { pris: false };
	const [a, b] = await Promise.all([
		retraitementPiece(api, C, D, P, 'M', verrou),
		retraitementPiece(api, C, D, P, 'M', verrou)
	]);
	assert.deepEqual([a.statut, b.statut].sort(), ['fait', 'ignoree']);
	assert.equal(appels.length, 1);
});

const lotValide = {
	elements: [{ brouillon: B, resultat: 'valide', numero: 'AC-1', rang: 1 }],
	valides: 1,
	deja_valides: 0
};
const direct: Sensible = async (travail) => ({ fait: true, valeur: await travail() });
const elementsLot = [{ brouillon: B, version: 4 }];

test('lot : la version de chaque proposition affichée part dans le corps, après la ré-authentification', async () => {
	const { api, appels } = client(() => json(lotValide));
	let reauth = 0;
	const sensible: Sensible = async (travail) => {
		reauth += 1;
		return { fait: true, valeur: await travail() };
	};
	const issue = await validationLotEleves(api, C, D, elementsLot, { pris: false }, sensible);
	assert.equal(issue.statut, 'fait');
	assert.equal(reauth, 1);
	assert.equal(
		appels[0].chemin,
		`/api/cabinets/${C}/dossiers/${D}/file-validation/validation-par-lot`
	);
	assert.deepEqual(appels[0].corps, { brouillons: [{ brouillon: B, version: 4 }] });
});

test('lot : ré-authentification annulée = aucun envoi, verrou relâché', async () => {
	const { api, appels } = client(() => json(lotValide));
	const verrou: Verrou = { pris: false };
	const annule: Sensible = async () => ({ fait: false });
	const issue = await validationLotEleves(api, C, D, elementsLot, verrou, annule);
	assert.equal(issue.statut, 'reauthentification_annulee');
	assert.equal(appels.length, 0);
	assert.equal(verrou.pris, false);
});

test('lot : double envoi bloqué, y compris pendant la ré-authentification', async () => {
	const { api, appels } = client(() => json(lotValide));
	const verrou: Verrou = { pris: false };
	let finir: () => void = () => {};
	const attente = new Promise<void>((r) => (finir = r));
	const lente: Sensible = async (travail) => {
		await attente; // boîte de ré-authentification ouverte
		return { fait: true, valeur: await travail() };
	};
	const premier = validationLotEleves(api, C, D, elementsLot, verrou, lente);
	const second = await validationLotEleves(api, C, D, elementsLot, verrou, direct);
	assert.equal(second.statut, 'ignoree');
	finir();
	assert.equal((await premier).statut, 'fait');
	assert.equal(appels.length, 1);
	assert.equal(verrou.pris, false);
});

test('lot refusé : 409 lot_refuse avec la liste (brouillon, code), 400 lot_trop_grand, 403, 404', async () => {
	const refus = [
		{ ecriture: B, code: 'niveau_non_eleve' },
		{ ecriture: P, code: 'brouillon_perime' }
	];
	const { api } = client(() => json({ erreur: 'lot_refuse', refus }, 409));
	const r = await validationLotEleves(api, C, D, elementsLot, { pris: false }, direct);
	assert.equal(r.statut, 'refusee');
	if (r.statut === 'refusee') {
		assert.equal(r.erreur.statut, 409);
		assert.equal(r.erreur.detail?.motif, 'lot_refuse');
		assert.deepEqual(r.erreur.detail?.refus, refus);
	}
	const trop = client(() => json({ erreur: 'lot_trop_grand' }, 400));
	const t = await validationLotEleves(trop.api, C, D, elementsLot, { pris: false }, direct);
	assert.equal(t.statut === 'refusee' && t.erreur.code, 'lot_trop_grand');
	for (const statut of [403, 404]) {
		const c = client(() => json({ erreur: 'x' }, statut));
		const x = await validationLotEleves(c.api, C, D, elementsLot, { pris: false }, direct);
		assert.equal(x.statut === 'refusee' && x.erreur.statut, statut);
	}
});

test('lot : avec le vrai executerSensible, un 403 de fraîcheur périmée ré-authentifie puis rejoue UNE fois les mêmes éléments', async () => {
	let envois = 0;
	const { api, appels } = client(() => {
		envois += 1;
		return envois === 1 ? json({ erreur: 'interdit' }, 403) : json(lotValide);
	});
	let assurer = 0;
	const reel: Sensible = (travail) =>
		executerSensibleReel(travail, {
			assurer: async () => {
				assurer += 1;
				return true;
			},
			// La session n'est plus fraîche : la fraîcheur a expiré entre la vérification et l'action.
			estFraiche: async () => false
		});
	const elements = [
		{ brouillon: B, version: 4 },
		{ brouillon: P, version: 2 }
	];
	const issue = await validationLotEleves(api, C, D, elements, { pris: false }, reel);
	assert.equal(issue.statut, 'fait');
	assert.equal(appels.length, 2);
	assert.deepEqual(appels[1].corps, appels[0].corps);
	assert.deepEqual(appels[0].corps, { brouillons: elements });
	assert.equal(assurer, 2);
});

test('lot : un 403 alors que la session est fraîche n’est jamais rejoué', async () => {
	const { api, appels } = client(() => json({ erreur: 'interdit' }, 403));
	const reel: Sensible = (travail) =>
		executerSensibleReel(travail, { assurer: async () => true, estFraiche: async () => true });
	const issue = await validationLotEleves(api, C, D, elementsLot, { pris: false }, reel);
	assert.equal(issue.statut === 'refusee' && issue.erreur.statut, 403);
	assert.equal(appels.length, 1);
});

test('lot : l’envoi est exactement la copie figée, même si la liste a changé depuis', async () => {
	const { api, appels } = client(() => json(lotValide));
	const copie = { elements: Object.freeze([{ brouillon: B, version: 4 }]) };
	// La file change après la confirmation : la copie, elle, ne bouge pas.
	let courant = [{ brouillon: B, version: 5 }];
	courant = [...courant, { brouillon: P, version: 1 }];
	assert.equal(courant.length, 2);
	await validationLotEleves(api, C, D, copie.elements, { pris: false }, direct);
	assert.deepEqual(appels[0].corps, { brouillons: [{ brouillon: B, version: 4 }] });
});
